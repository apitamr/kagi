/*!
 * The rows as JSON (Table | JSON) in place of the grid: read only in ui's `ValueView`, or over
 * rows the grid can edit, a JSON editor whose Apply turns the edits into pending changes
 * (`json_rows`).
 */

use crate::views::{tool_bar::tool_bar, workspace::text_editor};
use gpui::{
    AnyElement, App, Context, Entity, SharedString, Subscription, WeakEntity, Window, div,
    prelude::*,
};
use kagi_core::IdInsert;
use ui::{
    Editor, Language, SegmentedControl, TextEdit, ToggleItem, ValueView, prelude::*, pretty_json,
};

use super::document_cards::{DocumentCards, DocumentCardsEvent};

/// What a tab shows of its rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DataView {
    /// The grid.
    #[default]
    Table,
    /// The rows as JSON.
    Json,
}

impl DataView {
    const ALL: [Self; 2] = [Self::Table, Self::Json];

    fn label(self) -> &'static str {
        match self {
            Self::Table => "Table",
            Self::Json => "JSON",
        }
    }
}

type Action<T> = fn(&mut T, &mut Window, &mut Context<T>);

/// What the editor's buttons say.
#[derive(Debug, Clone, Copy)]
pub struct EditorWords {
    /// The button applying the edits.
    pub apply: &'static str,
    /// Its tooltip.
    pub apply_tip: &'static str,
    /// The button dropping them.
    pub revert: &'static str,
    /// Its tooltip.
    pub revert_tip: &'static str,
}

impl EditorWords {
    /// A table's rows: the edits become pending changes.
    pub const ROWS: Self = Self {
        apply: "Apply to rows",
        apply_tip: "Changed, added and removed objects become pending changes, \
                    reviewed and saved like the table's",
        revert: "Revert",
        revert_tip: "Drop the typing and show the rows again",
    };
    /// A page of documents, saved at once like MongoDB's own client.
    pub const DOCUMENTS: Self = Self {
        apply: "Update documents",
        apply_tip: "Save the changed documents now: fields set and removed, \
                    documents added and deleted",
        revert: "Cancel",
        revert_tip: "Drop the typing and show the documents as cards again",
    };
    /// One document, saved at once.
    pub const DOCUMENT: Self = Self {
        apply: "Update",
        apply_tip: "Save this document now: fields set and removed",
        revert: "Cancel",
        revert_tip: "Drop the typing and show the document again",
    };
}

enum Shown {
    Viewer(Entity<ValueView>),
    Editor(Entity<Editor>),
    Cards(Entity<DocumentCards>),
}

/// Where read-only JSON starts when written again.
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// At its top, unfolded: a new page.
    #[default]
    Top,
    /// Where the shown one was scrolled, its folds kept: the same page read again, as Live does.
    Kept,
}

/// What a tab does with its cards' events.
pub type OnCards<T> = fn(&mut T, &DocumentCardsEvent, &mut Window, &mut Context<T>);

/// The JSON of a tab's rows, and whether it shows instead of the grid.
#[derive(Default)]
pub struct JsonPane {
    /// The table's when unset.
    words: Option<EditorWords>,
    view: DataView,
    shown: Option<Shown>,
    stale: bool,
    /// The editor's text as last written, to tell typing not applied yet.
    written: String,
    /**
     * A write was held back for typing not applied: the JSON isn't due again
     * until it is replaced (Apply, Revert, a new page).
     */
    held: bool,
    /// Redraws the tab as the editor's text changes, so its buttons follow.
    watching: Option<Subscription>,
    cards_events: Option<Subscription>,
    /// Documents show as one array in the editor (Edit all), not as cards.
    whole: bool,
    /**
     * What the collection holds of the page the typing was written from, where a save stopped
     * part way and the page was read again under it: Apply compares the typing with these.
     */
    typed_over: Option<Vec<String>>,
    place: Place,
}

impl JsonPane {
    /// What the editor's buttons say.
    pub fn set_words(&mut self, words: EditorWords) {
        self.words = Some(words);
    }

    /// Shows the grid or the JSON.
    pub fn set_view(&mut self, view: DataView) {
        self.view = view;
    }

    /// Whether the JSON shows instead of the grid.
    pub fn shows_json(&self) -> bool {
        self.view == DataView::Json
    }

    /// Where the next read-only JSON starts.
    pub fn set_place(&mut self, place: Place) {
        self.place = place;
    }

    /// The rows changed: the JSON is written again when it next shows.
    pub fn invalidate(&mut self) {
        self.stale = true;
    }

    /// Whether the JSON shows and must be written again.
    pub fn is_due(&self) -> bool {
        self.shows_json() && ((self.stale && !self.held) || self.shown.is_none())
    }

    /// Redraws the tab whenever the editor's text changes, so Apply and Revert follow it.
    pub fn watch<T: 'static>(&mut self, cx: &mut Context<T>) {
        if self.watching.is_some() {
            return;
        }
        if let Some(Shown::Editor(editor)) = &self.shown {
            self.watching = Some(cx.observe(editor, |_, _, cx| cx.notify()));
        }
    }

    /// Documents as one array in the editor (`true`, Edit all) or as cards.
    pub fn set_whole(&mut self, whole: bool) {
        self.whole = whole;
    }

    /// Documents were saved: they show as cards again, none being edited.
    pub fn saved(&mut self, cx: &mut App) {
        self.whole = false;
        if let Some(Shown::Cards(cards)) = &self.shown {
            cards.update(cx, DocumentCards::cancel);
        }
    }

    /**
     * A save of the typing stopped part way: `documents` are what the collection now
     * holds of its page, for Apply to compare it with.
     */
    pub fn keep_typed_over(&mut self, documents: Vec<String>) {
        self.typed_over = Some(documents);
    }

    /// What the typing is compared with where it outlived its page.
    pub fn typed_over(&self) -> Option<&[String]> {
        self.typed_over.as_deref()
    }

    /// Whether documents show as one array in the editor.
    pub fn is_whole(&self) -> bool {
        self.whole
    }

    /**
     * Shows `documents` as cards, their events going to `on_event`. Made the first time
     * with the `window`; without it they stay due.
     */
    pub fn show_cards<T: 'static>(
        &mut self,
        documents: &[String],
        editable: bool,
        window: Option<&mut Window>,
        on_event: OnCards<T>,
        cx: &mut Context<T>,
    ) {
        if let Some(Shown::Cards(cards)) = &self.shown {
            cards.update(cx, |cards, cx| cards.set_documents(documents, editable, cx));
        } else {
            let Some(window) = window else {
                return;
            };
            let cards = cx.new(|cx| DocumentCards::new(documents, editable, cx));
            self.cards_events = Some(cx.subscribe_in(
                &cards,
                window,
                move |tab, _, event, window, cx| on_event(tab, event, window, cx),
            ));
            self.shown = Some(Shown::Cards(cards));
            self.watching = None;
        }
        self.held = false;
        self.stale = false;
        self.typed_over = None;
    }

    /// The cards, while they show, for tests.
    #[cfg(test)]
    pub fn cards(&self) -> Option<&Entity<DocumentCards>> {
        match &self.shown {
            Some(Shown::Cards(cards)) => Some(cards),
            _ => None,
        }
    }

    /// Whether the editor, or a document card, holds typing not applied yet.
    pub fn is_dirty(&self, cx: &App) -> bool {
        match &self.shown {
            Some(Shown::Editor(editor)) => editor.read(cx).text() != self.written,
            Some(Shown::Cards(cards)) => cards.read(cx).is_dirty(cx),
            Some(Shown::Viewer(_)) | None => false,
        }
    }

    /**
     * Shows `json`, editable or not; making the viewer or editor needs the `window` (without it,
     * it stays due). Typing not applied yet is kept, and the JSON stays due, unless `replace`.
     */
    pub fn show(
        &mut self,
        json: &str,
        editable: bool,
        replace: bool,
        window: Option<&mut Window>,
        cx: &mut App,
    ) {
        if editable && !replace && self.is_dirty(cx) {
            self.held = true;
            return;
        }
        self.held = false;
        self.typed_over = None;
        let text = pretty_json(json).unwrap_or_else(|| json.to_owned());
        match (&self.shown, editable) {
            (Some(Shown::Editor(editor)), true) => {
                self.written.clone_from(&text);
                editor.update(cx, |editor, cx| editor.set_text(text, cx));
            }
            (Some(Shown::Viewer(viewer)), false) => {
                let place = std::mem::take(&mut self.place);
                viewer.update(cx, |viewer, cx| {
                    // The same text again (Live reading the row shown) stays as it is.
                    if place == Place::Kept || viewer.current() == text {
                        viewer.replace_value(text, cx);
                    } else {
                        viewer.set_value(text, cx);
                    }
                });
            }
            (_, true) => {
                let Some(window) = window else {
                    return;
                };
                self.written.clone_from(&text);
                let editor = text_editor(Language::Json, text, window, cx);
                self.shown = Some(Shown::Editor(editor));
                self.watching = None;
            }
            (_, false) => {
                let viewer = cx.new(ValueView::new);
                viewer.update(cx, |viewer, cx| viewer.set_value(text, cx));
                self.shown = Some(Shown::Viewer(viewer));
            }
        }
        self.stale = false;
    }

    /// The edited JSON, while the editor shows.
    pub fn edited(&self, cx: &App) -> Option<String> {
        match &self.shown {
            Some(Shown::Editor(editor)) => Some(editor.read(cx).text().to_owned()),
            _ => None,
        }
    }

    /// Puts `inserts` (new documents' `_id`s) in the editor's text as one undo step.
    pub fn insert_in_editor(&self, inserts: &[IdInsert], cx: &mut App) {
        let Some(Shown::Editor(editor)) = &self.shown else {
            return;
        };
        editor.update(cx, |editor, cx| {
            let edits = inserts
                .iter()
                .map(|insert| {
                    let at = editor.offset_to_position(insert.at);
                    TextEdit {
                        start: at,
                        end: at,
                        new_text: insert.text.clone().into(),
                    }
                })
                .collect();
            editor.apply_edits(edits, cx);
        });
    }

    /// The JSON shown, for tests.
    #[cfg(test)]
    pub fn text(&self, cx: &App) -> Option<String> {
        match &self.shown {
            Some(Shown::Viewer(viewer)) => Some(viewer.read(cx).current().to_owned()),
            Some(Shown::Editor(editor)) => Some(editor.read(cx).text().to_owned()),
            Some(Shown::Cards(_)) | None => None,
        }
    }

    /// Types `text` into the editor, for tests.
    #[cfg(test)]
    pub fn type_text(&self, text: &str, cx: &mut App) {
        if let Some(Shown::Editor(editor)) = &self.shown {
            editor.update(cx, |editor, cx| editor.set_text(text.to_owned(), cx));
        }
    }

    /// Table | JSON: the choice goes to `tab`'s `set` (its `set_data_view`).
    pub fn switcher<T: 'static>(
        &self,
        tab: WeakEntity<T>,
        set: fn(&mut T, DataView, &mut Window, &mut Context<T>),
    ) -> AnyElement {
        SegmentedControl::new("data-view")
            .xsmall()
            .items(DataView::ALL.map(|v| ToggleItem::new(v.label()).label(v.label())))
            .value(self.view.label())
            .on_change(move |value: &SharedString, window, cx| {
                if let Some(view) = DataView::ALL
                    .into_iter()
                    .find(|v| v.label() == value.as_ref())
                {
                    tab.update(cx, |tab, cx| set(tab, view, window, cx)).ok();
                }
            })
            .into_any_element()
    }

    /// The JSON in place of `rows` while it shows; an editor's buttons run `apply` and `revert`.
    pub fn wrap<T: 'static>(
        &self,
        rows: AnyElement,
        tab: WeakEntity<T>,
        (apply, revert): (Action<T>, Action<T>),
        cx: &App,
    ) -> AnyElement {
        if !self.shows_json() {
            return rows;
        }
        match &self.shown {
            Some(Shown::Viewer(viewer)) => viewer.clone().into_any_element(),
            Some(Shown::Cards(cards)) => cards.clone().into_any_element(),
            Some(Shown::Editor(editor)) => {
                let words = self.words.unwrap_or(EditorWords::ROWS);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(
                        tool_bar("json-toolbar", cx)
                            .child(
                                Button::new("json-apply")
                                    .label(words.apply)
                                    .icon(IconName::Check)
                                    .outline()
                                    .xsmall()
                                    .disabled(!self.is_dirty(cx))
                                    .tooltip(words.apply_tip)
                                    .on_click({
                                        let tab = tab.clone();
                                        move |_, window, cx| {
                                            tab.update(cx, |tab, cx| apply(tab, window, cx)).ok();
                                        }
                                    }),
                            )
                            .child(
                                Button::new("json-revert")
                                    .label(words.revert)
                                    .icon(IconName::Undo)
                                    .outline()
                                    .xsmall()
                                    .disabled(!self.is_dirty(cx))
                                    .tooltip(words.revert_tip)
                                    .on_click(move |_, window, cx| {
                                        tab.update(cx, |tab, cx| revert(tab, window, cx)).ok();
                                    }),
                            ),
                    )
                    .child(div().flex_1().min_h_0().child(editor.clone()))
                    .into_any_element()
            }
            None => rows,
        }
    }
}
