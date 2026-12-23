//! A broker's table tab publishes: Publish opens the dialog filled from the selected row.

use gpui::{Context, IntoElement, Window};
use kagi_core::Value;
use ui::prelude::*;

use super::TableTab;
use crate::views::workspace::io::publish::{self, Draft};

impl TableTab {
    /// The Publish button, where the table's rows are messages or where they go.
    pub(super) fn render_publish(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        self.source.table.publish.is_some().then(|| {
            Button::new("publish")
                .icon(IconName::Send)
                .label("Publish")
                .outline()
                .xsmall()
                .tooltip("Publish a message, filled from the selected one to send it again")
                .on_click(cx.listener(|this, _, window, cx| this.publish(window, cx)))
        })
    }

    fn publish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (draft, left_out) = self.publish_draft(cx);
        publish::open(self.session.clone(), draft, window, cx);
        if let Some((title, description)) = left_out {
            window.push_toast(
                cx,
                ui::Toast::new(title)
                    .description(description)
                    .variant(ui::ToastVariant::Warning),
            );
        }
    }

    /// The selected row as a draft, and what it had to leave out (a payload not kept, a key of bytes).
    fn publish_draft(&self, cx: &Context<Self>) -> (Draft, Option<(&'static str, &'static str)>) {
        let (Some(from), Some(grid), Some(shown)) =
            (self.source.table.publish, &self.grid, &self.shown)
        else {
            return (Draft::default(), None);
        };
        let Some(row) = grid
            .read(cx)
            .selected_row()
            .and_then(|row| shown.rows.get(row))
        else {
            return (Draft::default(), None);
        };
        let cell = |name: Option<&str>| {
            let name = name?;
            shown
                .columns
                .iter()
                .position(|c| c.name == name)
                .and_then(|ix| row.get(ix))
        };
        let text = |name: Option<&str>| {
            cell(name)
                .and_then(Value::export_text)
                .map_or_default(std::borrow::Cow::into_owned)
        };
        let body = cell(from.body);
        let key = cell(from.key);
        let left_out = if matches!(body, Some(Value::Null)) {
            Some((
                "Its payload wasn't kept",
                "The message was too large to keep: type the payload to send.",
            ))
        } else if matches!(key, Some(Value::Bytes(_))) {
            Some((
                "Its key isn't text",
                "A key of bytes can't be typed: type one, or send it with none.",
            ))
        } else {
            None
        };
        // Bytes go again as they came, never as their hex.
        let binary = match body {
            Some(Value::Bytes(bytes)) => Some(bytes.clone()),
            _ => None,
        };
        let draft = Draft {
            topic: text(from.to),
            exchange: text(from.exchange),
            key: match key {
                Some(Value::Bytes(_)) => String::new(),
                _ => text(from.key),
            },
            payload: if binary.is_some() {
                String::new()
            } else {
                text(from.body)
            },
            binary,
            qos: match cell(from.qos) {
                Some(Value::Int(qos)) => u8::try_from(*qos).unwrap_or(0),
                _ => 0,
            },
            retain: matches!(cell(from.retain), Some(Value::Bool(true))),
        };
        (draft, left_out)
    }
}
