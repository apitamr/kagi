/*!
 * Find in rows: a bar over a tab's grid that keeps only the rows with a cell containing
 * the text typed (ui's `Table::set_filter`, on the rows already read).
 */

use gpui::{
    AnyElement, App, Context, Entity, Focusable, KeyBinding, SharedString, Subscription, Window,
    actions, div, prelude::*, rems,
};
use ui::prelude::*;
use ui::{InputEvent, Table, TextInput};

actions!(find_bar, [CloseFind]);

const FIND_CONTEXT: &str = "RowsFind";

/// Registers Esc closing the find bar: a fixed key, like closing a dialog.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", CloseFind, Some(FIND_CONTEXT))]);
}

type Handler<T> = fn(&mut T, &mut Context<T>);
type Close<T> = fn(&mut T, &mut Window, &mut Context<T>);

/// The open find bar.
pub struct FindBar {
    input: Entity<TextInput>,
    _changes: Subscription,
}

impl FindBar {
    /// A bar whose text changes go to `changed`, its box saying `placeholder`.
    pub fn new<T: 'static>(
        placeholder: &'static str,
        changed: Handler<T>,
        window: &mut Window,
        cx: &mut Context<T>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextInput::new(window, cx)
                .small()
                .prefix_icon(IconName::Search)
                .placeholder(placeholder)
        });
        let typing = cx.subscribe(&input, move |tab, _, event: &InputEvent, cx| {
            if let InputEvent::Change(_) = event {
                changed(tab, cx);
            }
        });
        Self {
            input,
            _changes: typing,
        }
    }

    /// Puts the cursor in the box.
    pub fn focus(&self, window: &mut Window, cx: &mut App) {
        self.input.focus_handle(cx).focus(window, cx);
    }

    /// The text to find.
    pub fn text(&self, cx: &App) -> SharedString {
        self.input.read(cx).text().clone()
    }

    /// Finds `text` in `grid`'s rows.
    pub fn apply(&self, grid: &Entity<Table>, cx: &mut App) {
        let text = self.text(cx);
        grid.update(cx, |grid, cx| grid.set_filter(&text, cx));
    }

    /// Types `text`, for tests.
    #[cfg(test)]
    pub fn type_text(&self, text: &str, cx: &mut App) {
        self.input
            .update(cx, |input, cx| input.set_text(text.to_owned(), cx));
    }

    /// The bar: the box, how many of `grid`'s rows it keeps, and a close button running `close`.
    pub fn render<T: 'static>(
        &self,
        grid: &Entity<Table>,
        close: Close<T>,
        cx: &mut Context<T>,
    ) -> AnyElement {
        let c = cx.theme().colors;
        let grid = grid.read(cx);
        let (shown, total) = (grid.visible_row_count(), grid.row_count());
        let count = if shown == total {
            format!("{total} rows")
        } else {
            format!("{shown} of {total} rows")
        };
        div()
            .key_context(FIND_CONTEXT)
            .on_action(cx.listener(move |this, _: &CloseFind, window, cx| {
                close(this, window, cx);
            }))
            .flex()
            .flex_none()
            .items_center()
            .gap_2()
            .h(Size::Medium.control_height())
            .px_2()
            .border_b_1()
            .border_color(c.border)
            .child(div().w(rems(18.)).child(self.input.clone()))
            .child(
                div()
                    .flex_1()
                    .text_xs()
                    .text_color(c.muted_foreground)
                    .child(count),
            )
            .child(
                Button::new("close-find")
                    .icon(IconName::X)
                    .ghost()
                    .xsmall()
                    .tooltip("Close the find bar")
                    .on_click(cx.listener(move |this, _, window, cx| close(this, window, cx))),
            )
            .into_any_element()
    }
}
