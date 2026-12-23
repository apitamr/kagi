//! A page of documents (MongoDB's) as cards, each edited and saved on its own.

mod field_type;

use std::{collections::HashSet, ops::Range};

use gpui::{
    AnyElement, App, Context, Entity, EventEmitter, Focusable, SharedString, Subscription, Window,
    div, prelude::*,
};
use ui::{
    Editor, JsonText, Language, TextSelection, VariableList, VariableListState, prelude::*,
    pretty_json,
};

use crate::views::workspace::text_editor;

const BUSY: &str = "Update or cancel the document being edited first";
const CARD_LINES: usize = 20;
const EDITOR_LINES: f32 = 30.;

/// What the cards ask of their tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentCardsEvent {
    /// One document edited: `original` as stored, `edited` as typed.
    Update {
        /// The document before.
        original: String,
        /// Its edited JSON.
        edited: String,
    },
    /// Edit the whole page as one JSON array.
    EditAll,
}

struct CardEdit {
    at: usize,
    editor: Entity<Editor>,
    /// The editor's text when it opened, to tell typing.
    written: String,
    _watch: Subscription,
}

/// The page's documents as cards.
pub struct DocumentCards {
    /// As stored, compact: what a save compares with.
    originals: Vec<String>,
    shown: Vec<SharedString>,
    /// Selects text over all the cards, `lines` being each one's.
    selection: Entity<TextSelection>,
    lines: Vec<Range<usize>>,
    editable: bool,
    list: VariableListState,
    expanded: HashSet<usize>,
    editing: Option<CardEdit>,
    /// Why the last type picked couldn't be given, under the editor.
    note: Option<SharedString>,
}

impl EventEmitter<DocumentCardsEvent> for DocumentCards {}

impl DocumentCards {
    /// Cards for `documents` (Extended JSON), with pencils where `editable`.
    pub fn new(documents: &[String], editable: bool, cx: &mut Context<Self>) -> Self {
        let selection = cx.new(TextSelection::new);
        cx.observe(&selection, |_, _, cx| cx.notify()).detach();
        let mut cards = Self {
            originals: Vec::new(),
            shown: Vec::new(),
            selection,
            lines: Vec::new(),
            editable,
            list: VariableListState::new(0),
            expanded: HashSet::new(),
            editing: None,
            note: None,
        };
        cards.fill(documents, cx);
        cards
    }

    /// Shows `documents`, keeping the edited and opened cards when they are the same ones.
    pub fn set_documents(&mut self, documents: &[String], editable: bool, cx: &mut Context<Self>) {
        self.editable = editable;
        /*
         * Typing outlives the cards turning read only (the grid's changes
         * pending, which Update says to deal with first), not a new page.
         */
        if !editable && !self.is_dirty(cx) {
            self.editing = None;
        }
        if documents != self.originals.as_slice() {
            self.editing = None;
            self.expanded.clear();
            self.fill(documents, cx);
        }
        self.list.remeasure();
        cx.notify();
    }

    fn fill(&mut self, documents: &[String], cx: &mut Context<Self>) {
        self.originals = documents.to_vec();
        self.shown = documents
            .iter()
            .map(|doc| pretty_json(doc).unwrap_or_else(|| doc.clone()).into())
            .collect();
        let texts = self.shown.iter().map(AsRef::as_ref);
        self.lines = self
            .selection
            .update(cx, |selection, _| selection.set_texts(texts));
        self.list.reset(documents.len());
    }

    /// Opens document `at` in an editor, closing another one.
    pub fn edit(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.shown.get(at).filter(|_| self.editable) else {
            return;
        };
        if self.is_dirty(cx) {
            return;
        }
        let text = text.to_string();
        let editor = text_editor(Language::Json, text.clone(), window, cx);
        window.focus(&editor.focus_handle(cx), cx);
        let watch = cx.observe(&editor, |this: &mut Self, _, cx| {
            if let Some(edit) = &this.editing {
                this.list.remeasure_items(edit.at..edit.at + 1);
            }
            cx.notify();
        });
        self.note = None;
        let before = self.editing.as_ref().map(|edit| edit.at);
        self.editing = Some(CardEdit {
            at,
            editor,
            written: text,
            _watch: watch,
        });
        for card in before.into_iter().chain([at]) {
            self.list.remeasure_items(card..card + 1);
        }
        cx.notify();
    }

    /// Closes the editor, its typing dropped.
    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        self.note = None;
        if let Some(edit) = self.editing.take() {
            self.list.remeasure_items(edit.at..edit.at + 1);
        }
        cx.notify();
    }

    /// Asks the tab to save the edited card.
    pub fn update(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &self.editing else {
            return;
        };
        let Some(original) = self.originals.get(edit.at) else {
            return;
        };
        cx.emit(DocumentCardsEvent::Update {
            original: original.clone(),
            edited: edit.editor.read(cx).text().to_owned(),
        });
    }

    /// Whether the edited card holds typing.
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.editing
            .as_ref()
            .is_some_and(|edit| edit.editor.read(cx).text() != edit.written)
    }

    /// The document being edited, for tests.
    #[cfg(test)]
    pub fn editing(&self) -> Option<usize> {
        self.editing.as_ref().map(|edit| edit.at)
    }

    /// Puts the edited card's cursor on line `row`, for tests.
    #[cfg(test)]
    pub fn go_to_row(&self, row: usize, cx: &mut App) {
        if let Some(edit) = &self.editing {
            edit.editor
                .update(cx, |editor, cx| editor.go_to_row(row, cx));
        }
    }

    /// The edited card's text and why a type couldn't be given, for tests.
    #[cfg(test)]
    pub fn edited(&self, cx: &App) -> Option<(String, Option<SharedString>)> {
        let edit = self.editing.as_ref()?;
        Some((edit.editor.read(cx).text().to_owned(), self.note.clone()))
    }

    /// Types `text` into the edited card, for tests.
    #[cfg(test)]
    pub fn type_text(&self, text: &str, cx: &mut App) {
        if let Some(edit) = &self.editing {
            edit.editor
                .update(cx, |editor, cx| editor.set_text(text.to_owned(), cx));
        }
    }

    fn render_header(&self, at: usize, editing: bool, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.theme().colors;
        let busy = self.is_dirty(cx);
        div()
            .flex()
            .items_center()
            .gap_1()
            .child(
                div()
                    .flex_1()
                    .text_color(c.muted_foreground)
                    .child(format!("Document {}", at + 1)),
            )
            .map(|this| {
                if editing {
                    let dirty = self.is_dirty(cx);
                    this.children(self.type_menu(at, cx))
                        .child(
                            Button::new(("card-update", at))
                                .label("Update")
                                .icon(IconName::Check)
                                .ghost()
                                .xsmall()
                                .disabled(!dirty)
                                .tooltip("Save this document now: fields set and removed")
                                .on_click(cx.listener(|this, _, _, cx| this.update(cx))),
                        )
                        .child(
                            Button::new(("card-cancel", at))
                                .label("Cancel")
                                .ghost()
                                .xsmall()
                                .tooltip("Drop the typing")
                                .on_click(cx.listener(|this, _, _, cx| this.cancel(cx))),
                        )
                } else {
                    this.when(self.editable, |this| {
                        this.child(
                            Button::new(("card-edit", at))
                                .icon(IconName::Pencil)
                                .ghost()
                                .xsmall()
                                .disabled(busy)
                                .tooltip(if busy { BUSY } else { "Edit this document" })
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.edit(at, window, cx);
                                })),
                        )
                    })
                }
            })
            .into_any_element()
    }

    fn render_card(&self, at: usize, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.theme().colors;
        let Some(span) = self.lines.get(at).cloned() else {
            return div().into_any_element();
        };
        let editing = self.editing.as_ref().filter(|edit| edit.at == at);
        let lines = span.len();
        let whole = self.expanded.contains(&at) || lines <= CARD_LINES;
        let header = self.render_header(at, editing.is_some(), cx);
        let body = match editing {
            Some(edit) => {
                let editor = edit.editor.read(cx);
                let most = editor.line_height() * EDITOR_LINES;
                let text = editor.text_height().min(most);
                let note = self
                    .note
                    .clone()
                    .map(|note| div().text_color(cx.theme().colors.destructive).child(note));
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            // Vim's mode line goes under the text, not over it.
                            .h(text.max(editor.line_height() * 3.) + editor.status_bar_height())
                            .child(edit.editor.clone()),
                    )
                    .children(note)
                    .into_any_element()
            }
            None => div()
                .flex()
                .flex_col()
                .child(JsonText::new(
                    &self.selection,
                    if whole {
                        span
                    } else {
                        span.start..span.start + CARD_LINES
                    },
                ))
                .when(!whole, |this| {
                    this.child(
                        div()
                            .id(("card-more", at))
                            .text_color(c.muted_foreground)
                            .cursor_pointer()
                            .hover(|style| style.text_color(c.foreground))
                            .child(format!("Show all {lines} lines"))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.expanded.insert(at);
                                this.list.remeasure_items(at..at + 1);
                                cx.notify();
                            })),
                    )
                })
                .into_any_element(),
        };
        div()
            .px_2()
            .pt_2()
            .child(
                div()
                    .id(("document-card", at))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_2()
                    .py_1()
                    .radius(Radius::Xl, cx)
                    .border_1()
                    .border_color(if editing.is_some() { c.ring } else { c.border })
                    .bg(c.card)
                    .child(header)
                    .child(body),
            )
            .into_any_element()
    }
}

impl Render for DocumentCards {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let count = self.originals.len();
        let list = self.list.clone();
        let busy = self.is_dirty(cx);
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(c.background)
            .text_size(cx.theme().metrics.font_size_sm)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap_1()
                    .h(Size::Medium.control_height())
                    .px_2()
                    .border_b_1()
                    .border_color(c.border)
                    .child(
                        div()
                            .flex_1()
                            .text_color(c.muted_foreground)
                            .child(match count {
                                1 => "1 document".to_owned(),
                                n => format!("{n} documents"),
                            }),
                    )
                    .when(self.editable, |this| {
                        this.child(
                            Button::new("cards-edit-all")
                                .label("Edit all")
                                .icon(IconName::Pencil)
                                .ghost()
                                .xsmall()
                                .disabled(busy)
                                .tooltip(if busy {
                                    BUSY
                                } else {
                                    "Edit the page's documents as one JSON array: \
                                     add and remove documents too"
                                })
                                .on_click(cx.listener(|_, _, _, cx| {
                                    cx.emit(DocumentCardsEvent::EditAll);
                                })),
                        )
                    }),
            )
            .child(
                TextSelection::area(&self.selection, move |by, _| list.scroll_by(by), cx)
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(
                        VariableList::new(
                            &self.list,
                            cx.processor(|this, at, _, cx| this.render_card(at, cx)),
                        )
                        .flex_1()
                        .pb_2(),
                    ),
            )
    }
}
