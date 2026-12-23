//! The Compare tab's toolbar.

use crate::views::tool_bar::tool_bar;
use gpui::{ClipboardItem, Context, IntoElement, SharedString, div, prelude::*, px};
use ui::prelude::*;

use super::{CompareSide, CompareTab, Mode, Outcome, PICKER_WIDTH, TARGET_WIDTH, namespaces, rows};

impl CompareTab {
    fn mode_switch(&self, cx: &mut Context<Self>) -> SegmentedControl {
        SegmentedControl::new("compare-mode")
            .items(Mode::ALL.map(|mode| ToggleItem::new(mode.key()).label(mode.label())))
            .value(self.mode.key())
            .xsmall()
            .on_change(cx.listener(|this, key: &SharedString, _, cx| {
                if let Some(mode) = Mode::ALL.into_iter().find(|m| m.key() == key.as_ref()) {
                    this.mode = mode;
                    this.outcome = Outcome::Idle;
                    // A comparison still reading is of the other mode.
                    this.load = None;
                    cx.notify();
                }
            }))
    }

    pub(super) fn render_toolbar(
        &self,
        peers: &[CompareSide],
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let c = cx.theme().colors;
        let target = self.target(peers, cx);
        let script = match &self.outcome {
            Outcome::Done { script, .. } if !script.is_empty() => Some(script.clone()),
            _ => None,
        };
        let caption = |text: &'static str| {
            div()
                .flex_none()
                .text_xs()
                .text_color(c.muted_foreground)
                .child(text)
        };
        tool_bar("compare-toolbar", cx)
            .child(self.mode_switch(cx))
            .child(div().w_2())
            .child(caption("Source"))
            .child(
                picker(
                    "compare-source",
                    &namespaces(&self.source.catalog, cx),
                    &self.source_namespace,
                    "Schema\u{2026}",
                )
                .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                    this.source_namespace = value.to_string();
                    this.table = None;
                    this.outcome = Outcome::Idle;
                    this.load = None;
                    cx.notify();
                })),
            )
            .child(
                Icon::new(IconName::ArrowRight)
                    .xsmall()
                    .color(c.muted_foreground),
            )
            .child(caption("Target"))
            .child(self.target_picker(peers, target.as_ref(), cx))
            .when(self.mode == Mode::Rows, |bar| {
                let tables = rows::keyed_tables(&self.source, &self.source_namespace, cx);
                bar.child(
                    picker(
                        "compare-table",
                        &tables,
                        self.table.as_deref().unwrap_or_default(),
                        "Table\u{2026}",
                    )
                    .on_change(cx.listener(
                        |this, value: &SharedString, _, cx| {
                            this.table = Some(value.to_string());
                            cx.notify();
                        },
                    )),
                )
            })
            .child(div().w_2())
            .child(
                Button::new("compare-run")
                    .icon(IconName::GitMerge)
                    .label("Compare")
                    .xsmall()
                    .disabled(target.is_none() || matches!(self.outcome, Outcome::Loading))
                    .on_click(cx.listener(|this, _, _, cx| this.compare(cx))),
            )
            .child(div().flex_1())
            .child(copy_button(script))
    }

    fn target_picker(
        &self,
        peers: &[CompareSide],
        target: Option<&(CompareSide, String)>,
        cx: &mut Context<Self>,
    ) -> Select {
        let items: Vec<SelectItem> = peers
            .iter()
            .flat_map(|peer| {
                namespaces(&peer.catalog, cx)
                    .into_iter()
                    .map(move |namespace| {
                        SelectItem::new(target_value(&peer.key, &namespace), namespace.clone())
                            .selected_label(format!("{} \u{b7} {namespace}", peer.label))
                            .group(peer.label.clone())
                    })
            })
            .collect();
        Select::new("compare-target")
            .searchable(items.len() > 8)
            .items(items)
            .value(target.map(|(peer, namespace)| target_value(&peer.key, namespace)))
            .placeholder("Schema\u{2026}")
            .width(px(TARGET_WIDTH))
            .xsmall()
            .on_change(cx.listener(|this, value: &SharedString, _, cx| {
                this.pick_target(value, cx);
            }))
    }

    /// Picks the target from a picker's `value`, forgetting the last comparison.
    pub(super) fn pick_target(&mut self, value: &str, cx: &mut Context<Self>) {
        if let Some((key, namespace)) = value.split_once(TARGET_SEPARATOR) {
            self.target = Some((key.to_owned().into(), namespace.to_owned()));
            self.outcome = Outcome::Idle;
            self.load = None;
        }
        cx.notify();
    }
}

/// A control character, so no name holds it.
const TARGET_SEPARATOR: char = '\u{1f}';

/// A target picker's value for `namespace` of the session `key`.
pub(super) fn target_value(key: &str, namespace: &str) -> SharedString {
    format!("{key}{TARGET_SEPARATOR}{namespace}").into()
}

fn copy_button(script: Option<SharedString>) -> Button {
    Button::new("compare-copy-sql")
        .icon(IconName::Copy)
        .ghost()
        .xsmall()
        .disabled(script.is_none())
        .tooltip("Copy the SQL that brings the target in line, to run in a query tab of it")
        .on_click(move |_, window, cx| {
            if let Some(script) = &script {
                cx.write_to_clipboard(ClipboardItem::new_string(script.to_string()));
                window.push_toast(
                    cx,
                    Toast::new("Copied the SQL").variant(ToastVariant::Success),
                );
            }
        })
}

fn picker(id: &'static str, namespaces: &[String], value: &str, placeholder: &str) -> Select {
    Select::new(id)
        .placeholder(placeholder.to_owned())
        .items(
            namespaces
                .iter()
                .map(|name| SelectItem::new(name.clone(), name.clone())),
        )
        .value((!value.is_empty()).then(|| SharedString::from(value.to_owned())))
        .searchable(namespaces.len() > 8)
        .width(px(PICKER_WIDTH))
        .xsmall()
}
