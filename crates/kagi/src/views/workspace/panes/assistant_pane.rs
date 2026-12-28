//! The assistant: a chat about the connection beside its tabs. It writes queries and never runs one.

use futures::StreamExt as _;
use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, EventEmitter, FocusHandle, Focusable,
    IntoElement, Render, SharedString, Subscription, Task, Window, div, prelude::*,
};
use kagi_core::{
    AnswerEnd, AnswerPart, AnswerPiece, AssistantSettings, ChatId, Exchange, SavedChats,
    answer_parts, chat_request, context_percent, grouped, recent_chat, that_fit,
};
use ui::{Block, BlockKind, Language, RichDocument, RichTextEditor, RichTextEvent, prelude::*};

use crate::{
    state::{
        app_settings::{self, AppSettings},
        assistant,
        keymap::{self, Shortcut},
    },
    views::{settings::OpenAssistantSettings, tool_bar::tool_bar},
};

const KEY_CONTEXT: &str = "AssistantPane";
const INPUT_CONTEXT: &str = "AssistantPane > TextInput";
const FIELD: &str = "Assistant";
const INPUT_ROWS: usize = 3;

/// Sending a question and breaking its line, as chats have them.
pub fn shortcuts() -> [Shortcut; 2] {
    [
        Shortcut::new(
            "send-question",
            "Send the question to the assistant",
            "Queries",
            "enter",
            Some(INPUT_CONTEXT),
            || Box::new(ui::InputSubmit),
        )
        .in_field(FIELD)
        .plain_keys(),
        Shortcut::new(
            "new-line-in-question",
            "New line in the question",
            "Queries",
            "shift-enter",
            Some(INPUT_CONTEXT),
            || Box::new(ui::InputNewLine),
        )
        .in_field(FIELD)
        .plain_keys(),
    ]
}

/// What the pane asks of the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantEvent {
    /// The user sent this question: [`AssistantPane::ask`] it, with what it is about.
    Asked(String),
    /// Open this query in a tab, not run.
    Open(String),
    /// Hide the pane.
    Close,
}

/// An exchange and how it is drawn.
struct Shown {
    exchange: Exchange,
    /// The answer's parts, as text that can be selected.
    parts: Vec<(AnswerPart, Entity<RichTextEditor>)>,
    /// How much of the answer `parts` are of: they are made as they come into view.
    drawn: usize,
}

impl From<Exchange> for Shown {
    fn from(exchange: Exchange) -> Self {
        Self {
            exchange,
            parts: Vec::new(),
            drawn: 0,
        }
    }
}

/// How full the model's context is.
struct ChatContext {
    /// The model counted for: another's says nothing.
    service: AssistantSettings,
    used: u64,
    /// What it reads at once, if its service says.
    limit: Option<u64>,
}

/// From here on, in percent, the context's fill is a warning.
const NEARLY_FULL: u64 = 80;

/// The chat and its question box.
pub struct AssistantPane {
    context: Option<ChatContext>,
    /// The chat shown.
    chat: ChatId,
    exchanges: Vec<Shown>,
    saved: SavedChats,
    /// What the code of an answer is colored as.
    language: Language,
    list: VariableListState,
    input: Entity<TextInput>,
    /// The answer arriving; dropping it stops it.
    arriving: Option<Task<()>>,
    _subscriptions: [Subscription; 4],
}

impl AssistantPane {
    /// The latest of the chats `saved` before, about a database whose queries are in `language`.
    pub fn new(
        language: Language,
        saved: SavedChats,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .placeholder("Ask about this database, or for a query")
                .multi_line(INPUT_ROWS)
                .small()
        });
        let subscriptions = [
            cx.subscribe(&input, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Submit(_) => this.send(cx),
                InputEvent::Change(_) => cx.notify(),
                InputEvent::Focus | InputEvent::Blur => {}
            }),
            cx.observe_global::<AppSettings>(|this, cx| {
                // The text's size may have changed.
                this.list.remeasure();
                cx.notify();
            }),
            cx.on_release(|this, _| this.keep_arriving()),
            cx.on_app_quit(|this, _| {
                this.keep_arriving();
                async {}
            }),
        ];
        let chat = saved.latest();
        let exchanges: Vec<Shown> = saved.chat(chat).into_iter().map(Shown::from).collect();
        let list = VariableListState::bottom_aligned(exchanges.len());
        list.follow_tail();
        Self {
            context: None,
            chat,
            exchanges,
            saved,
            language,
            list,
            input,
            arriving: None,
            _subscriptions: subscriptions,
        }
    }

    fn can_send(&self, cx: &App) -> bool {
        self.arriving.is_none()
            && app_settings::current(cx).assistant.is_set_up()
            && !self.input.read(cx).text().trim().is_empty()
    }

    fn send(&mut self, cx: &mut Context<Self>) {
        if !self.can_send(cx) {
            return;
        }
        let question = self.input.read(cx).text().trim().to_owned();
        self.input.update(cx, |input, cx| input.set_text("", cx));
        cx.emit(AssistantEvent::Asked(question));
    }

    fn recent(&self, room: usize, cx: &App) -> Vec<&Exchange> {
        let chat = self.exchanges.iter().map(|shown| &shown.exchange);
        // Half: the schema and the query need theirs.
        recent_chat(chat, &service(cx), room / 2)
    }

    /// What was asked and answered lately, as much as [`Self::request`] sends along.
    pub fn said(&self, room: usize, cx: &App) -> String {
        self.recent(room, cx)
            .into_iter()
            .flat_map(|exchange| [&exchange.question, "\n", &exchange.answer, "\n"])
            .collect()
    }

    /// The request for `sent`, a question with what it is about, under `rules` and after the newest of the chat that fits `room`.
    pub fn request(&self, sent: &str, rules: &str, room: usize, cx: &App) -> String {
        let service = &app_settings::current(cx).assistant;
        chat_request(service, rules, &self.recent(room, cx), sent)
    }

    /// Asks `question` with the first of `requests`, or the next, with less, if the model can't read that.
    pub fn ask(
        &mut self,
        question: String,
        requests: Vec<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let count = requests.len();
        let requests = match self.context(cx).and_then(|context| context.limit) {
            Some(limit) => that_fit(requests, limit),
            None => requests,
        };
        let ix = self.exchanges.len();
        let exchange = Exchange {
            chat: self.chat,
            partial: requests.len() < count,
            ..Exchange::new(question, service(cx))
        };
        self.exchanges.push(exchange.into());
        self.list.splice(ix..ix, 1);
        self.list.follow_tail();
        let mut answer = assistant::ask(requests, cx);
        self.arriving = Some(cx.spawn_in(window, async move |this, cx| {
            let end = loop {
                match answer.next().await {
                    Some(Ok(AnswerPiece::Text(text))) => {
                        if this.update(cx, |this, cx| this.add(&text, cx)).is_err() {
                            return;
                        }
                    }
                    Some(Ok(AnswerPiece::Tokens(count))) => {
                        this.update(cx, |this, cx| this.count(count.total, cx)).ok();
                    }
                    Some(Ok(AnswerPiece::Partial)) => {
                        this.update(cx, |this, _| this.note_partial()).ok();
                    }
                    Some(Ok(AnswerPiece::End)) => break AnswerEnd::Whole,
                    Some(Ok(AnswerPiece::CutShort)) | None => break AnswerEnd::CutShort,
                    Some(Err(error)) => break AnswerEnd::Failed(error.to_string()),
                }
            };
            this.update_in(cx, |this, window, cx| this.end(end, window, cx))
                .ok();
        }));
        cx.notify();
    }

    /// The context of the model set up now, if it was counted.
    fn context(&self, cx: &App) -> Option<&ChatContext> {
        let service = &app_settings::current(cx).assistant;
        self.context
            .as_ref()
            .filter(|context| context.service == *service)
    }

    /// Notes that the chat takes `used` tokens, and looks up of how many.
    fn count(&mut self, used: u64, cx: &mut Context<Self>) {
        let service = app_settings::current(cx).assistant.clone();
        let limit = self.context(cx).and_then(|context| context.limit);
        // A model of the user's own can be started anew with another context.
        let looks = limit.is_none() || service.is_local();
        self.context = Some(ChatContext {
            service: service.clone(),
            used,
            limit,
        });
        cx.notify();
        if !looks {
            return;
        }
        let limit = assistant::context_length(cx);
        cx.spawn(async move |this, cx| {
            let limit = limit.await;
            this.update(cx, |this, cx| {
                if let Some(context) = &mut this.context
                    && context.service == service
                {
                    context.limit = limit;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn render_context(&self, cx: &App) -> Option<impl IntoElement + use<>> {
        let context = self.context(cx)?;
        let used = grouped(context.used);
        let percent = context
            .limit
            .map(|limit| context_percent(context.used, limit));
        let (label, tip) = match (percent, context.limit) {
            (Some(percent), Some(limit)) => (
                match percent {
                    0 => "ctx <1%".to_owned(),
                    percent => format!("ctx {percent}%"),
                },
                format!(
                    "{used} of the {} tokens the model reads at once",
                    grouped(limit)
                ),
            ),
            _ => (
                format!("ctx {used}"),
                "Tokens the chat takes; the service doesn't say how many the model reads at once"
                    .to_owned(),
            ),
        };
        let color = if percent.is_some_and(|percent| percent >= NEARLY_FULL) {
            cx.theme().syntax.warning
        } else {
            cx.theme().colors.muted_foreground
        };
        Some(
            div()
                .id("assistant-context")
                .debug_selector(|| "assistant-context".into())
                .flex_none()
                .text_xs()
                .text_color(color)
                .tooltip(Tooltip::text(tip))
                .child(label),
        )
    }

    /// Notes that the answer arriving is by a model that read only part of the question.
    fn note_partial(&mut self) {
        if let Some(last) = self.exchanges.last_mut() {
            last.exchange.partial = true;
        }
    }

    fn add(&mut self, text: &str, cx: &mut Context<Self>) {
        if let Some(last) = self.exchanges.last_mut() {
            last.exchange.answer.push_str(text);
            self.remeasure_last();
            cx.notify();
        }
    }

    /// Ends the answer arriving. A question that got none goes back to the box, to send again.
    fn end(&mut self, end: AnswerEnd, window: &mut Window, cx: &mut Context<Self>) {
        self.arriving = None;
        if let Some(Shown { exchange, .. }) = self.exchanges.last_mut() {
            if matches!(end, AnswerEnd::Failed(_))
                && exchange.answer.is_empty()
                && self.input.read(cx).text().is_empty()
            {
                let question = exchange.question.clone();
                self.input
                    .update(cx, |input, cx| input.set_text(question, cx));
            }
            exchange.end = Some(end);
            tell_unsaved(self.saved.add(exchange), window, cx);
            self.remeasure_last();
        }
        cx.notify();
    }

    /// Keeps an answer still arriving as far as it came, before the pane goes.
    fn keep_arriving(&mut self) {
        if self.arriving.take().is_some()
            && let Some(Shown { exchange, .. }) = self.exchanges.last_mut()
        {
            exchange.end = Some(AnswerEnd::Stopped);
            self.saved.add(exchange).ok();
        }
    }

    fn remeasure_last(&self) {
        let count = self.exchanges.len();
        self.list.remeasure_items(count.saturating_sub(1)..count);
    }

    /// Shows the chat `id`, a new one if nothing was asked in it. An answer still arriving stops, and is kept as far as it came.
    fn open_chat(&mut self, id: ChatId, window: &mut Window, cx: &mut Context<Self>) {
        if self.arriving.is_some() {
            self.end(AnswerEnd::Stopped, window, cx);
        }
        self.context = None;
        self.chat = id;
        self.exchanges = self.saved.chat(id).into_iter().map(Shown::from).collect();
        self.list.reset(self.exchanges.len());
        self.list.follow_tail();
        window.focus(&self.input.focus_handle(cx), cx);
        cx.notify();
    }

    fn new_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_chat(self.saved.unused_id(), window, cx);
    }

    fn delete_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.arriving = None;
        tell_unsaved(self.saved.remove(self.chat), window, cx);
        self.new_chat(window, cx);
    }

    /// The answers so far and whether each failed, for tests.
    #[cfg(test)]
    pub fn answers(&self) -> Vec<(String, Option<String>)> {
        self.exchanges
            .iter()
            .map(|Shown { exchange, .. }| {
                let failed = match &exchange.end {
                    Some(AnswerEnd::Failed(why)) => Some(why.clone()),
                    _ => None,
                };
                (exchange.answer.clone(), failed)
            })
            .collect()
    }

    /// Has `text` arrive as part of an answer that goes on, for tests.
    #[cfg(test)]
    pub fn arrive(&mut self, question: &str, text: &str, cx: &mut Context<Self>) {
        let exchange = Exchange {
            chat: self.chat,
            ..Exchange::new(question.to_owned(), service(cx))
        };
        self.exchanges.push(exchange.into());
        self.list.reset(self.exchanges.len());
        self.arriving = Some(Task::ready(()));
        self.add(text, cx);
    }

    /// The first part of the first answer, for tests.
    #[cfg(test)]
    pub fn first_part(&self) -> Option<Entity<RichTextEditor>> {
        let (_, view) = self.exchanges.first()?.parts.first()?;
        Some(view.clone())
    }

    /// The tokens used and the model's limit, for tests.
    #[cfg(test)]
    pub fn context_used(&self, cx: &App) -> Option<(u64, Option<u64>)> {
        self.context(cx)
            .map(|context| (context.used, context.limit))
    }

    /// The question box's text, for tests.
    #[cfg(test)]
    pub fn typed(&self, cx: &App) -> String {
        self.input.read(cx).text().to_string()
    }

    /// Shows a chat as if it had been held, for the snapshots.
    #[cfg(feature = "snapshot")]
    pub fn preview(&mut self, question: &str, answer: &str, cx: &mut Context<Self>) {
        let exchange = Exchange {
            answer: answer.to_owned(),
            end: Some(AnswerEnd::Whole),
            chat: self.chat,
            ..Exchange::new(question.to_owned(), service(cx))
        };
        self.saved.add(&exchange).ok();
        self.exchanges.push(exchange.into());
        self.list.reset(self.exchanges.len());
        self.context = Some(ChatContext {
            service: app_settings::current(cx).assistant.clone(),
            used: 3120,
            limit: Some(32_768),
        });
        cx.notify();
    }

    fn render_chats(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let chats = self.saved.chats();
        let trigger = Button::new("assistant-chats")
            .icon(IconName::Clock)
            .ghost()
            .tooltip("Earlier chats")
            .disabled(chats.iter().all(|(id, _)| *id == self.chat));
        let mut menu = DropdownMenu::new("assistant-chats-menu", trigger)
            .align(PopupAlign::End)
            .label("Chats");
        for (id, title) in chats {
            let pane = cx.weak_entity();
            menu = menu.item(MenuItem::new(title).checked(id == self.chat).on_select(
                move |window, cx| {
                    pane.update(cx, |this, cx| this.open_chat(id, window, cx))
                        .ok();
                },
            ));
        }
        div().debug_selector(|| "chats".into()).child(menu)
    }

    fn render_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        tool_bar("assistant-bar", cx)
            .child(Icon::new(IconName::Sparkles).xsmall())
            .child(div().flex_1().min_w_0().truncate().child("Assistant"))
            .child(
                div().debug_selector(|| "new-chat".into()).child(
                    Button::new("assistant-new")
                        .icon(IconName::Plus)
                        .ghost()
                        .tooltip("New chat")
                        .disabled(self.exchanges.is_empty())
                        .on_click(cx.listener(|this, _, window, cx| this.new_chat(window, cx))),
                ),
            )
            .child(self.render_chats(cx))
            .child(
                div().debug_selector(|| "delete-chat".into()).child(
                    Button::new("assistant-delete")
                        .icon(IconName::Trash)
                        .ghost()
                        .tooltip("Delete this chat")
                        .disabled(self.exchanges.is_empty())
                        .on_click(cx.listener(|this, _, window, cx| this.delete_chat(window, cx))),
                ),
            )
            .child(
                Button::new("assistant-settings")
                    .icon(IconName::Settings)
                    .ghost()
                    .tooltip("The assistant's settings")
                    .on_click(|_, window, cx| {
                        window.dispatch_action(Box::new(OpenAssistantSettings), cx);
                    }),
            )
            .child(
                Button::new("assistant-close")
                    .icon(IconName::X)
                    .ghost()
                    .tooltip_keys(
                        "Hide the assistant",
                        keymap::hint("assistant", cx).unwrap_or_default(),
                    )
                    .on_click(cx.listener(|_, _, _, cx| cx.emit(AssistantEvent::Close))),
            )
    }

    /// Brings the parts of exchange `ix` up to its answer.
    fn draw(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let language = self.language;
        let Some(shown) = self.exchanges.get_mut(ix) else {
            return;
        };
        if shown.drawn == shown.exchange.answer.len() {
            return;
        }
        shown.drawn = shown.exchange.answer.len();
        let parts = answer_parts(&shown.exchange.answer);
        shown.parts.truncate(parts.len());
        for (at, part) in parts.into_iter().enumerate() {
            match shown.parts.get_mut(at) {
                Some((drawn, _)) if *drawn == part => {}
                Some((drawn, view)) => {
                    view.update(cx, |view, cx| view.set_document(document(&part), cx));
                    *drawn = part;
                }
                None => {
                    let view = cx.new(|cx| {
                        RichTextEditor::new(window, cx)
                            .read_only(true)
                            .bare(true)
                            .code_language(language)
                            .document(document(&part))
                    });
                    cx.subscribe(&view, |_, _, event: &RichTextEvent, cx| {
                        // The model wrote it: only the web, never a file or another app.
                        if let RichTextEvent::LinkClicked(url) = event
                            && (url.starts_with("https://") || url.starts_with("http://"))
                        {
                            cx.open_url(url);
                        }
                    })
                    .detach();
                    shown.parts.push((part, view));
                }
            }
        }
    }

    fn render_exchange(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.draw(ix, window, cx);
        let Some(Shown {
            exchange, parts, ..
        }) = self.exchanges.get(ix)
        else {
            return div().into_any_element();
        };
        let c = cx.theme().colors;
        let silent = parts.is_empty();
        let answer: Vec<AnyElement> = parts
            .iter()
            .enumerate()
            .map(|(at, (part, view))| match part {
                AnswerPart::Text(_) => div().w_full().child(view.clone()).into_any_element(),
                AnswerPart::Code { text, closed } => {
                    // One cut short can still be a valid query, and a wider one than was meant.
                    let whole = *closed || exchange.end == Some(AnswerEnd::Whole);
                    render_code((ix, at), view.clone(), whole.then(|| text.clone()), cx)
                        .into_any_element()
                }
            })
            .collect();
        let note = |text: &str, color| {
            div()
                .w_full()
                .text_xs()
                .text_color(color)
                .child(SharedString::from(text.to_owned()))
                .into_any_element()
        };
        let muted = c.muted_foreground;
        let failed = matches!(exchange.end, Some(AnswerEnd::Failed(_)));
        let partial = (exchange.partial && exchange.end.is_some() && !failed).then(|| {
            let partial = "The model could only read part of the schema, the chat or the query, \
                           so check this one well.";
            note(partial, cx.theme().syntax.warning)
        });
        let end = match &exchange.end {
            None if silent => Some(Spinner::new().xsmall().into_any_element()),
            Some(AnswerEnd::Whole) if silent => Some(note("The model sent no answer.", muted)),
            None | Some(AnswerEnd::Whole) => None,
            Some(AnswerEnd::CutShort) => {
                let cut = "The answer was cut short: this isn't all of it.";
                Some(note(cut, muted))
            }
            Some(AnswerEnd::Stopped) => Some(note("Stopped.", muted)),
            Some(AnswerEnd::Failed(why)) => Some(note(why, c.destructive)),
        };
        div()
            .id(("exchange", ix))
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .child(
                div()
                    .w_full()
                    .p_2()
                    .radius(Radius::Lg, cx)
                    .bg(c.element_selected)
                    .child(SharedString::from(exchange.question.clone())),
            )
            .children(answer)
            .children(partial)
            .children(end)
            .into_any_element()
    }

    fn render_question_box(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let host = app_settings::current(cx)
            .assistant
            .host()
            .unwrap_or_default();
        let button = if self.arriving.is_some() {
            Button::new("assistant-stop")
                .icon(IconName::CircleStop)
                .label("Stop")
                .outline()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.end(AnswerEnd::Stopped, window, cx);
                }))
        } else {
            Button::new("assistant-send")
                .icon(IconName::Send)
                .label("Send")
                .keys(keymap::hint("send-question", cx).unwrap_or_default())
                .disabled(!self.can_send(cx))
                .on_click(cx.listener(|this, _, _, cx| this.send(cx)))
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .gap_2()
            .p_2()
            .border_t_1()
            .border_color(c.border)
            .child(self.input.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(c.muted_foreground)
                            .child(format!("Goes to {host}, never with rows.")),
                    )
                    .children(self.render_context(cx))
                    .child(button),
            )
    }

    fn render_chat(&self, cx: &mut Context<Self>) -> AnyElement {
        let empty = |state: EmptyState| {
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(state.icon(IconName::Sparkles))
                .into_any_element()
        };
        if !app_settings::current(cx).assistant.is_set_up() {
            let set_up = Button::new("assistant-set-up")
                .label("Set it up")
                .outline()
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(OpenAssistantSettings), cx);
                });
            return empty(
                EmptyState::new()
                    .title("No AI service yet")
                    .description(
                        "Use a service you have a key for, or a model on this computer. \
                         Nothing is sent until you ask.",
                    )
                    .action(set_up),
            );
        }
        let chat = if self.exchanges.is_empty() {
            empty(
                EmptyState::new()
                    .title("Ask about this database")
                    .description(
                        "It knows the schema and the query in front. It writes queries; you run them.",
                    ),
            )
        } else {
            VariableList::new(&self.list, cx.processor(Self::render_exchange))
                .flex_1()
                .min_h_0()
                .into_any_element()
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(chat)
            .child(self.render_question_box(cx))
            .into_any_element()
    }
}

/// Where a question asked now goes.
fn service(cx: &App) -> String {
    let set = &app_settings::current(cx).assistant;
    set.origin().unwrap_or_default()
}

fn tell_unsaved(saved: kagi_core::Result<()>, window: &mut Window, cx: &mut App) {
    if let Err(error) = saved {
        window.push_toast(
            cx,
            Toast::new("Could not save the chat")
                .description(error.to_string())
                .variant(ToastVariant::Warning),
        );
    }
}

/// What a part of an answer reads as.
fn document(part: &AnswerPart) -> RichDocument {
    match part {
        AnswerPart::Text(text) => RichDocument::from_markdown(text),
        AnswerPart::Code { text, .. } => {
            RichDocument::from_blocks(vec![Block::new(BlockKind::Code, text.as_str())])
        }
    }
}

/// A query of an answer in its `view`; the `whole` of it, once there, to open or copy.
fn render_code(
    (exchange, part): (usize, usize),
    view: Entity<RichTextEditor>,
    whole: Option<String>,
    cx: &mut Context<AssistantPane>,
) -> impl IntoElement {
    let c = cx.theme().colors;
    div()
        .id(SharedString::from(format!("code-{exchange}-{part}")))
        .w_full()
        .flex()
        .flex_col()
        .radius(Radius::Lg, cx)
        .border_1()
        .border_color(c.border)
        .bg(c.card)
        .child(view)
        .when_some(whole, |this, code| {
            let (opened, copied) = (code.clone(), code);
            this.child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .p_1()
                    .border_t_1()
                    .border_color(c.border)
                    .child(
                        div().debug_selector(|| "open-answer".into()).child(
                            Button::new("open")
                                .icon(IconName::Code)
                                .label("Open in a query tab")
                                .ghost()
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.emit(AssistantEvent::Open(opened.clone()));
                                })),
                        ),
                    )
                    .child(
                        Button::new("copy")
                            .icon(IconName::Copy)
                            .label("Copy")
                            .ghost()
                            .on_click(move |_, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                            }),
                    ),
            )
        })
}

impl EventEmitter<AssistantEvent> for AssistantPane {}

impl Focusable for AssistantPane {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Render for AssistantPane {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("assistant")
            .key_context(KEY_CONTEXT)
            .size_full()
            .flex()
            .flex_col()
            .bg(cx.theme().colors.panel)
            .text_size(cx.theme().metrics.font_size)
            .child(self.render_bar(cx))
            .child(self.render_chat(cx))
    }
}
