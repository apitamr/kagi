//! A table's page as JSON: edits become the grid's pending changes; MongoDB's documents save at once.

use gpui::{Context, Window};
use kagi_core::{
    DocumentChange, Error, document_edits, documents_after, new_document_ids, new_object_id,
    rows_json, with_ids,
};
use ui::prelude::*;

use super::TableTab;
use crate::views::workspace::{
    ddl::confirm_statement,
    editing::{Editing, save_question},
    panes::{document_cards::DocumentCardsEvent, json_pane::EditorWords, json_rows::Applied},
};

impl TableTab {
    /// Writes the page as JSON while it shows; typing not applied yet stays unless `replace`.
    pub(super) fn follow_json(
        &mut self,
        window: Option<&mut Window>,
        replace: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.json.shows_json() || (!replace && !self.json.is_due()) {
            return;
        }
        // Documents save on their own: the grid's pending changes can't remove a field.
        if let Some(shown) = self
            .shown
            .as_ref()
            .filter(|shown| shown.documents.is_some())
        {
            // Read only while the grid has changes pending, which a save of documents would read past.
            let editable = self
                .editing
                .as_ref()
                .is_some_and(|editing| editing.changes.change_count() == 0);
            if self.json.is_whole() {
                let json = rows_json(shown);
                self.json.set_words(EditorWords::DOCUMENTS);
                self.json.show(&json, editable, replace, window, cx);
                self.json.watch(cx);
            } else {
                // The page is shared, so the cards borrow it, not self.
                let shown = shown.clone();
                let documents = shown.documents.as_deref().unwrap_or_default();
                self.json
                    .show_cards(documents, editable, window, Self::on_cards, cx);
            }
            return;
        }
        let editable = self.editing.as_ref().and_then(Editing::rows_as_json);
        match editable {
            Some(json) => {
                self.json.show(&json, true, replace, window, cx);
                self.json.watch(cx);
            }
            None => {
                if let Some(shown) = &self.shown {
                    let json = rows_json(shown);
                    self.json.show(&json, false, replace, window, cx);
                }
            }
        }
    }

    fn on_cards(
        &mut self,
        event: &DocumentCardsEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            DocumentCardsEvent::Update { original, edited } => {
                self.save_document(original, edited, window, cx);
            }
            DocumentCardsEvent::EditAll => {
                self.json.set_whole(true);
                self.json.invalidate();
                self.follow_json(Some(window), true, cx);
                cx.notify();
            }
        }
    }

    /// Revert: drops the typing and shows the rows again (documents as cards again).
    pub(crate) fn revert_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.json.set_whole(false);
        self.json.invalidate();
        self.follow_json(Some(window), true, cx);
        cx.notify();
    }

    /// Apply to rows: the edited JSON becomes the grid's pending changes, or says what is wrong with it.
    pub(crate) fn apply_json(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.json.edited(cx) else {
            return;
        };
        if self.is_busy() {
            window.push_toast(
                cx,
                Toast::new("Still busy with the rows: try again when it ends"),
            );
            return;
        }
        if let Some(documents) = self.compared_documents() {
            /*
             * New documents get the _id MongoDB would make, written in the
             * typing: kept after a save that stops part way, it still
             * names what was written, so Apply again saves only the rest.
             */
            let inserts = new_document_ids(&documents, &text, new_object_id);
            let changes = if inserts.is_empty() {
                document_edits(&documents, &text)
            } else {
                document_edits(&documents, &with_ids(&text, &inserts))
            };
            // Only what is saved changes the typing.
            if changes.is_ok() && !inserts.is_empty() {
                self.json.insert_in_editor(&inserts, cx);
            }
            match changes {
                Ok(changes) => self.save_documents(changes, window, cx),
                Err(error) => self.refuse(error.to_string(), window, cx),
            }
            return;
        }
        let (Some(editing), Some(grid)) = (self.editing.as_mut(), self.grid.clone()) else {
            return;
        };
        match editing.apply_json(&grid, &text, cx) {
            Applied::Nothing => {
                window.push_toast(cx, Toast::new("The JSON changes nothing"));
            }
            Applied::Refused => cx.notify(),
            Applied::Changed => {
                self.notice = None;
                self.refresh_grid(cx);
                self.json.invalidate();
                self.follow_json(Some(window), true, cx);
            }
        }
    }

    /// A document edited alone in the row view: saved now.
    pub(super) fn save_document(
        &mut self,
        original: &str,
        edited: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match document_edits(&[original.to_owned()], edited) {
            Ok(changes) => self.save_documents(changes, window, cx),
            Err(error) => self.refuse(error.to_string(), window, cx),
        }
    }

    /// Saves `changes` to the collection once the safe mode or Settings' warning agree, then reloads.
    fn save_documents(
        &mut self,
        changes: Vec<DocumentChange>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if changes.is_empty() {
            window.push_toast(cx, Toast::new("Nothing changed"));
            return;
        }
        if self.saving_documents.is_some() {
            window.push_toast(cx, Toast::new("Still saving the documents"));
            return;
        }
        let Some(editing) = self.editing.as_ref() else {
            window.push_toast(cx, Toast::new("These documents can't be edited"));
            return;
        };
        if editing.changes.change_count() > 0 {
            self.refuse(
                "Apply or discard the table's changes first".into(),
                window,
                cx,
            );
            return;
        }
        let target = editing.target.clone();
        let question = save_question(
            self.session.safe_mode(),
            changes.len(),
            &self.source.table.name,
            false,
        );
        let Some(question) = question else {
            self.save_documents_now(target, changes, window, cx);
            return;
        };
        let this = cx.weak_entity();
        confirm_statement(
            question,
            move |window, cx| {
                this.update(cx, |this, cx| {
                    this.save_documents_now(target, changes, window, cx);
                })
                .ok();
            },
            window,
            cx,
        );
    }

    /// [`Self::save_documents`] without asking.
    fn save_documents_now(
        &mut self,
        target: kagi_core::EditTarget,
        changes: Vec<DocumentChange>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let sent = changes.clone();
        let saving = self.session.apply_documents(target, changes, cx);
        self.saving_documents = Some(cx.spawn_in(window, async move |this, cx| {
            let saved = saving.await;
            this.update_in(cx, |this, window, cx| {
                this.saving_documents = None;
                match saved {
                    Ok(written) => {
                        let toast = match written {
                            1 => "Saved 1 document".to_owned(),
                            n => format!("Saved {n} documents"),
                        };
                        window.push_toast(cx, Toast::new(toast).variant(ToastVariant::Success));
                        this.json.saved(cx);
                        this.load(window, cx);
                    }
                    /*
                     * Without transactions, those written before stay:
                     * the page shows them, the typing waits for the rest.
                     */
                    Err(error @ Error::PartlySaved { done, .. }) => {
                        window.push_toast(
                            cx,
                            Toast::new("Not every document was saved")
                                .description(format!(
                                    "{error} The JSON is kept: Apply saves the rest."
                                ))
                                .variant(ToastVariant::Destructive),
                        );
                        if let Some(compared) = this.compared_documents() {
                            let written = sent.get(..done).unwrap_or_default();
                            this.json
                                .keep_typed_over(documents_after(&compared, written));
                        }
                        this.load(window, cx);
                    }
                    Err(error) => this.refuse(error.to_string(), window, cx),
                }
            })
            .ok();
        }));
    }

    /// What Edit all's typing is compared with: the page's documents, or what a save stopped part way left.
    fn compared_documents(&self) -> Option<Vec<String>> {
        if let Some(over) = self.json.typed_over() {
            return Some(over.to_vec());
        }
        self.shown.as_ref()?.documents.clone()
    }

    /// Says why over the rows, or in a toast where the rows can't be edited.
    fn refuse(&mut self, why: String, window: &mut Window, cx: &mut Context<Self>) {
        match self.editing.as_mut() {
            Some(editing) => editing.error = Some(why.into()),
            None => {
                window.push_toast(cx, Toast::new(why).variant(ToastVariant::Destructive));
            }
        }
        cx.notify();
    }
}
