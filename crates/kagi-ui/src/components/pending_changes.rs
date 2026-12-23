/*!
 * Pending-changes bar: a strip over a data grid that says how many edits
 * are unsaved and offers Apply, Undo and Discard, and Stop while they
 * are sent.
 */

use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, ElementId, IntoElement, RenderOnce, Window, div, prelude::*, px,
};

use super::Button;
use crate::{
    icon::IconName,
    styled::{Disableable, Sizable},
    theme::ActiveTheme,
};

mod list;

pub use list::{PendingEdit, PendingList};

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// A strip reading "3 changes in 2 rows" with Undo, Discard and Apply
/// buttons. Stateless: the app keeps a [`PendingList`], feeds it from
/// `TableEvent::CellEdited`/`CellsEdited`, and passes its counts here. With
/// nothing pending the bar takes no space, so it can stay in the layout.
///
/// ```ignore
/// PendingBar::new("pending")
///     .changes(list.len())
///     .rows(list.row_count())
///     .on_apply(|_, _, cx| { /* send the edits */ })
///     .on_discard(|_, _, cx| { /* write the originals back */ })
/// ```
#[derive(IntoElement)]
pub struct PendingBar {
    id: ElementId,
    changes: usize,
    rows: usize,
    applying: bool,
    on_apply: Option<ClickHandler>,
    on_undo: Option<ClickHandler>,
    on_discard: Option<ClickHandler>,
    on_stop: Option<ClickHandler>,
    trailing: Vec<AnyElement>,
}

impl PendingBar {
    /// A bar with no changes. The `id` must be unique among siblings.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            changes: 0,
            rows: 0,
            applying: false,
            on_apply: None,
            on_undo: None,
            on_discard: None,
            on_stop: None,
            trailing: Vec::new(),
        }
    }

    /// Number of edited cells; the bar shows only when it is above zero.
    #[must_use]
    pub fn changes(mut self, changes: usize) -> Self {
        self.changes = changes;
        self
    }

    /// Number of rows holding those cells (left out of the text if zero).
    #[must_use]
    pub fn rows(mut self, rows: usize) -> Self {
        self.rows = rows;
        self
    }

    /**
     * The app is sending the changes: Apply shows a spinner and the other
     * buttons are off until it finishes.
     */
    #[must_use]
    pub fn applying(mut self, applying: bool) -> Self {
        self.applying = applying;
        self
    }

    /// Called when Apply is clicked.
    #[must_use]
    pub fn on_apply(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_apply = Some(Rc::new(handler));
        self
    }

    /// Adds an Undo button that steps back the latest change.
    #[must_use]
    pub fn on_undo(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_undo = Some(Rc::new(handler));
        self
    }

    /// Called when Discard is clicked: write the original texts back.
    #[must_use]
    pub fn on_discard(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_discard = Some(Rc::new(handler));
        self
    }

    /**
     * Adds a Stop button, shown while [`Self::applying`], for a save that
     * can be stopped part way (a long delete).
     */
    #[must_use]
    pub fn on_stop(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_stop = Some(Rc::new(handler));
        self
    }

    /// Adds an element before the buttons (e.g. a "Review SQL" link).
    #[must_use]
    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing.push(element.into_any_element());
        self
    }
}

fn summary(changes: usize, rows: usize) -> String {
    let noun = if changes == 1 { "change" } else { "changes" };
    match rows {
        0 => format!("{changes} {noun}"),
        1 => format!("{changes} {noun} in 1 row"),
        rows => format!("{changes} {noun} in {rows} rows"),
    }
}

fn stop_button(id: ElementId, handler: ClickHandler) -> impl IntoElement {
    div().debug_selector(|| "pending-stop".into()).child(
        Button::new(id)
            .xsmall()
            .outline()
            .icon(IconName::Square)
            .label("Stop")
            .on_click(move |event, window, cx| handler(event, window, cx)),
    )
}

impl RenderOnce for PendingBar {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.changes == 0 {
            return div().into_any_element();
        }
        let theme = cx.theme();
        let c = theme.colors;
        let id = self.id.clone();
        let child_id = |name: &'static str| ElementId::NamedChild(id.clone().into(), name.into());
        let button = |name: &'static str, handler: Option<ClickHandler>, button: Button| {
            let disabled = self.applying || handler.is_none();
            let button = button
                .disabled(disabled)
                .on_click(move |event, window, cx| {
                    if let Some(handler) = &handler {
                        handler(event, window, cx);
                    }
                });
            div()
                .debug_selector(move || format!("pending-{name}"))
                .child(button)
        };
        let undo = self.on_undo.clone().map(|handler| {
            button(
                "undo",
                Some(handler),
                Button::new(child_id("undo"))
                    .xsmall()
                    .ghost()
                    .icon(IconName::Undo)
                    .label("Undo"),
            )
        });
        let discard = button(
            "discard",
            self.on_discard.clone(),
            Button::new(child_id("discard"))
                .xsmall()
                .outline()
                .label("Discard"),
        );
        let stop = self
            .applying
            .then(|| self.on_stop.clone())
            .flatten()
            .map(|handler| stop_button(child_id("stop"), handler));
        let apply = button(
            "apply",
            self.on_apply.clone(),
            Button::new(child_id("apply"))
                .xsmall()
                .icon(IconName::Save)
                .label("Apply")
                .loading(self.applying),
        );
        div()
            .id(self.id)
            .debug_selector(|| "pending-bar".into())
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .w_full()
            .h(px(32.))
            .px_2()
            .overflow_hidden()
            .border_b_1()
            .border_color(c.border)
            .bg(c.muted)
            .text_size(theme.metrics.font_size_sm)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size_2().flex_none().bg(theme.syntax.warning))
                    .child(
                        div()
                            .text_color(c.foreground)
                            .child(summary(self.changes, self.rows)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .children(self.trailing)
                    .children(undo)
                    .child(discard)
                    .children(stop)
                    .child(apply),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests;
