//! The edited card's Type menu: the field on the cursor's line given another BSON type.

use gpui::{AnyElement, App, Context, SharedString};
use kagi_core::{BsonType, field_at_row, retype_field};
use ui::{DropdownMenu, MenuItem, TextEdit, prelude::*};

use super::DocumentCards;

impl DocumentCards {
    /// Type: the cursor's field's type, a menu of the others.
    pub(super) fn type_menu(&self, at: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let edit = self.editing.as_ref().filter(|edit| edit.at == at)?;
        let editor = edit.editor.read(cx);
        let (row, _) = editor.cursor_position();
        let field = field_at_row(editor.text(), row);
        let on_field = field.is_some();
        // A bare number's stored type isn't in the text: none is checked.
        let current = field
            .filter(|field| !field.bare_number)
            .map(|field| field.kind);
        let label = match (on_field, current) {
            (_, Some(kind)) => kind.label(),
            (true, None) => "Number",
            (false, None) => "Type",
        };
        let cards = cx.weak_entity();
        let mut menu = DropdownMenu::new(
            ("card-type-menu", at),
            Button::new(("card-type", at))
                .label(label)
                .icon(IconName::ChevronDown)
                .ghost()
                .xsmall()
                .tooltip("The type of the field the cursor is on"),
        )
        .label("Field type");
        for kind in BsonType::ALL {
            let cards = cards.clone();
            menu = menu.item(
                MenuItem::new(kind.label())
                    .checked(current == Some(kind))
                    .disabled(!on_field)
                    .on_select(move |_, cx: &mut App| {
                        cards.update(cx, |cards, cx| cards.retype(kind, cx)).ok();
                    }),
            );
        }
        Some(menu.into_any_element())
    }

    /// Gives the field on the cursor's line type `to`, or says under the editor why it can't be.
    pub fn retype(&mut self, to: BsonType, cx: &mut Context<Self>) {
        let Some(edit) = &self.editing else {
            return;
        };
        let editor = edit.editor.clone();
        let (text, (row, _)) = {
            let editor = editor.read(cx);
            (editor.text().to_owned(), editor.cursor_position())
        };
        match retype_field(&text, row, to) {
            // The type it has already: nothing to undo later.
            Ok((range, value)) if text.get(range.clone()) == Some(value.as_str()) => {
                self.note = None;
            }
            Ok((range, value)) => {
                editor.update(cx, |editor, cx| {
                    let edit = TextEdit {
                        start: editor.offset_to_position(range.start),
                        end: editor.offset_to_position(range.end),
                        new_text: value.into(),
                    };
                    editor.apply_edits(vec![edit], cx);
                });
                self.note = None;
            }
            Err(error) => self.note = Some(SharedString::from(error.to_string())),
        }
        cx.notify();
    }
}
