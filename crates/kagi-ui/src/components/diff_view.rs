/*!
 * Diff view: two texts compared line by line, side by side or in one
 * column, with unchanged stretches folded away.
 */

mod inline;
mod myers;
mod pairing;
mod rows;
#[cfg(test)]
mod tests;

use std::{collections::HashSet, ops::Range};

use gpui::{
    AnyElement, App, Context, Div, FocusHandle, Focusable, HighlightStyle, Hsla, IntoElement,
    KeyBinding, Render, SharedString, StyledText, Window, actions, div, prelude::*, px,
};

pub use self::rows::Layout as DiffLayout;
use self::{
    myers::{Op, diff},
    rows::{Item, Row, change_starts, item_of, items, stats},
};
use super::{Button, Toggle, ToggleGroup, ToggleItem, VirtualList, VirtualListScrollHandle};
use crate::{
    icon::{Icon, IconName},
    styled::{Disableable, FocusRingExt, Sizable},
    theme::ActiveTheme,
};

actions!(
    diff_view,
    [
        /// Scrolls to the next change.
        NextChange,
        /// Scrolls to the previous change.
        PreviousChange
    ]
);

const KEY_CONTEXT: &str = "DiffView";
const ROW_HEIGHT: f32 = 20.;
const DEFAULT_CONTEXT: usize = 3;
const NUMBER_CHARS: usize = 5;

pub(crate) fn init(cx: &mut App) {
    let ctx = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("alt-down", NextChange, ctx),
        KeyBinding::new("f8", NextChange, ctx),
        KeyBinding::new("alt-up", PreviousChange, ctx),
        KeyBinding::new("shift-f8", PreviousChange, ctx),
    ]);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Same,
    Removed,
    Added,
    /// The other side of a change has no line here.
    Empty,
}

fn line(lines: &[SharedString], ix: Option<usize>) -> Option<&SharedString> {
    ix.and_then(|ix| lines.get(ix))
}

/**
 * Two texts compared. Stateful: create with `cx.new`, give it the texts
 * with [`Self::set_texts`], and move between changes with Alt+Down and
 * Alt+Up (or F8 and Shift+F8).
 *
 * - **Split** puts the old text left and the new right, pairing a block's
 *   deleted and added lines and marking which words of a pair changed;
 *   **unified** lists a block's deleted lines, then its added ones.
 * - Unchanged lines more than a few lines from a change fold into a bar
 *   that opens when clicked.
 * - Only visible rows render. Long lines are cut at the pane's edge.
 * - The diff is worked out when the texts or options change, on the
 *   calling thread; very different texts (over 1,500 edits in the
 *   unmatched middle) show that middle as one deletion and one insertion.
 *
 * ```ignore
 * let view = cx.new(DiffView::new);
 * view.update(cx, |v, cx| v.set_texts(old_ddl, new_ddl, cx));
 * ```
 */
pub struct DiffView {
    old: Vec<SharedString>,
    new: Vec<SharedString>,
    ops: Vec<Op>,
    layout: DiffLayout,
    context: usize,
    ignore_whitespace: bool,
    rows: Vec<Row>,
    items: Vec<Item>,
    /// Folds opened by a click, by their first row.
    expanded: HashSet<usize>,
    /// The first row of each block of changes.
    starts: Vec<usize>,
    current: Option<usize>,
    old_title: SharedString,
    new_title: SharedString,
    scroll: VirtualListScrollHandle,
    focus_handle: FocusHandle,
}

impl Focusable for DiffView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl DiffView {
    /// A view of two empty texts.
    #[must_use]
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            old: Vec::new(),
            new: Vec::new(),
            ops: Vec::new(),
            layout: DiffLayout::Split,
            context: DEFAULT_CONTEXT,
            ignore_whitespace: false,
            rows: Vec::new(),
            items: Vec::new(),
            expanded: HashSet::new(),
            starts: Vec::new(),
            current: None,
            old_title: "Before".into(),
            new_title: "After".into(),
            scroll: VirtualListScrollHandle::new(),
            focus_handle: cx.focus_handle().tab_stop(true),
        }
    }

    /// Sets the texts to compare (builder form of [`Self::set_texts`]).
    #[must_use]
    pub fn texts(mut self, old: &str, new: &str) -> Self {
        self.load(old, new);
        self
    }

    /// The names above the two sides (default "Before" and "After").
    #[must_use]
    pub fn titles(mut self, old: impl Into<SharedString>, new: impl Into<SharedString>) -> Self {
        self.old_title = old.into();
        self.new_title = new.into();
        self
    }

    /// Starts in this layout (default split).
    #[must_use]
    pub fn layout(mut self, layout: DiffLayout) -> Self {
        self.layout = layout;
        self.rebuild();
        self
    }

    /// Unchanged lines kept around each change (default 3).
    #[must_use]
    pub fn context(mut self, lines: usize) -> Self {
        self.context = lines;
        self.rebuild();
        self
    }

    /// Whether the layout is split.
    #[must_use]
    pub fn current_layout(&self) -> DiffLayout {
        self.layout
    }

    /// Lines deleted and added.
    #[must_use]
    pub fn stats(&self) -> (usize, usize) {
        stats(&self.ops)
    }

    /// Number of blocks of changes.
    #[must_use]
    pub fn changes(&self) -> usize {
        self.starts.len()
    }

    /// The change last moved to, from 0.
    #[must_use]
    pub fn current_change(&self) -> Option<usize> {
        self.current
    }

    /// Compares `old` with `new`, from the top.
    pub fn set_texts(&mut self, old: &str, new: &str, cx: &mut Context<Self>) {
        self.load(old, new);
        cx.notify();
    }

    /// Switches between split and unified.
    pub fn set_layout(&mut self, layout: DiffLayout, cx: &mut Context<Self>) {
        if self.layout != layout {
            self.layout = layout;
            self.rebuild();
            cx.notify();
        }
    }

    /// Compares lines ignoring differences in whitespace.
    pub fn set_ignore_whitespace(&mut self, ignore: bool, cx: &mut Context<Self>) {
        if self.ignore_whitespace != ignore {
            self.ignore_whitespace = ignore;
            self.compare();
            self.rebuild();
            cx.notify();
        }
    }

    /// Scrolls to the next change, wrapping to the first.
    pub fn next_change(&mut self, cx: &mut Context<Self>) {
        self.move_to_change(true, cx);
    }

    /// Scrolls to the previous change, wrapping to the last.
    pub fn prev_change(&mut self, cx: &mut Context<Self>) {
        self.move_to_change(false, cx);
    }

    /// Opens the fold that starts at row `start`.
    pub fn expand(&mut self, start: usize, cx: &mut Context<Self>) {
        if self.expanded.insert(start) {
            self.items = items(&self.rows, self.context, &self.expanded);
            cx.notify();
        }
    }

    fn load(&mut self, old: &str, new: &str) {
        let lines = |text: &str| {
            text.lines()
                .map(|l| SharedString::from(l.to_owned()))
                .collect()
        };
        self.old = lines(old);
        self.new = lines(new);
        self.compare();
        self.rebuild();
        self.scroll.scroll_to_item_top(0);
    }

    fn compare(&mut self) {
        let key = |line: &SharedString| -> String {
            if self.ignore_whitespace {
                line.split_whitespace().collect::<Vec<_>>().join(" ")
            } else {
                line.to_string()
            }
        };
        let (old, new): (Vec<String>, Vec<String>) = (
            self.old.iter().map(key).collect(),
            self.new.iter().map(key).collect(),
        );
        self.ops = diff(&old, &new);
    }

    /// Lays the script out as rows, folds and change positions.
    fn rebuild(&mut self) {
        let (old, new) = (&self.old, &self.new);
        let pairing = |deleted: &Range<usize>, added: &Range<usize>| {
            let text = |lines: &[SharedString], range: &Range<usize>| -> Vec<String> {
                lines[range.clone()]
                    .iter()
                    .map(ToString::to_string)
                    .collect()
            };
            let (before, after) = (text(old, deleted), text(new, added));
            let (before, after): (Vec<&str>, Vec<&str>) = (
                before.iter().map(String::as_str).collect(),
                after.iter().map(String::as_str).collect(),
            );
            pairing::pair(&before, &after)
                .into_iter()
                .map(|(o, n)| (o.map(|ix| deleted.start + ix), n.map(|ix| added.start + ix)))
                .collect()
        };
        self.rows = rows::rows(&self.ops, self.layout, &pairing);
        self.expanded.clear();
        self.items = items(&self.rows, self.context, &self.expanded);
        self.starts = change_starts(&self.rows);
        self.current = None;
    }

    fn move_to_change(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.starts.len();
        if count == 0 {
            return;
        }
        let next = match (self.current, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(ix), true) => (ix + 1) % count,
            (Some(ix), false) => (ix + count - 1) % count,
        };
        self.current = Some(next);
        if let Some(item) = item_of(&self.items, self.starts[next]) {
            self.scroll.scroll_to_item_top(item.saturating_sub(1));
        }
        cx.notify();
    }

    fn tint(tone: Tone, strong: bool, cx: &App) -> Option<Hsla> {
        let c = cx.theme().colors;
        let (color, soft, hard) = match tone {
            Tone::Added => (c.chart_2, 0.14, 0.38),
            Tone::Removed => (c.destructive, 0.12, 0.32),
            Tone::Empty => (c.muted, 0.5, 0.5),
            Tone::Same => return None,
        };
        Some(color.opacity(if strong { hard } else { soft }))
    }

    fn pane(
        number: Option<usize>,
        text: Option<&SharedString>,
        tone: Tone,
        marks: &[Range<usize>],
        cx: &App,
    ) -> Div {
        let c = cx.theme().colors;
        let sign = match tone {
            Tone::Added => "+",
            Tone::Removed => "-",
            _ => " ",
        };
        let body: AnyElement = match text {
            Some(text) => {
                let strong = Self::tint(tone, true, cx);
                let highlights = marks.iter().filter_map(|range| {
                    strong.map(|color| {
                        (
                            range.clone(),
                            HighlightStyle {
                                background_color: Some(color),
                                ..HighlightStyle::default()
                            },
                        )
                    })
                });
                StyledText::new(text.clone())
                    .with_highlights(highlights)
                    .into_any_element()
            }
            None => div().into_any_element(),
        };
        div()
            .flex()
            .items_center()
            .h(px(ROW_HEIGHT))
            .overflow_hidden()
            .whitespace_nowrap()
            .when_some(Self::tint(tone, false, cx), gpui::Styled::bg)
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .text_color(c.muted_foreground)
                    .child(number.map_or_else(
                        || " ".repeat(NUMBER_CHARS),
                        |n| format!("{:>NUMBER_CHARS$}", n + 1),
                    )),
            )
            .child(div().flex_none().text_color(c.muted_foreground).child(sign))
            .child(div().flex_1().min_w_0().pl_1().child(body))
    }

    fn render_row(&self, row: Row, cx: &App) -> AnyElement {
        let c = cx.theme().colors;
        match (row, self.layout) {
            (Row::Same { old, new }, DiffLayout::Split) => div()
                .flex()
                .child(
                    Self::pane(Some(old), line(&self.old, Some(old)), Tone::Same, &[], cx)
                        .flex_1()
                        .min_w_0(),
                )
                .child(
                    Self::pane(Some(new), line(&self.new, Some(new)), Tone::Same, &[], cx)
                        .flex_1()
                        .min_w_0()
                        .border_l_1()
                        .border_color(c.border),
                )
                .into_any_element(),
            (Row::Changed { old, new }, DiffLayout::Split) => {
                let (left, right) = (line(&self.old, old), line(&self.new, new));
                let (removed, added) = match (left, right) {
                    (Some(l), Some(r)) => inline::changed_ranges(l, r),
                    _ => (Vec::new(), Vec::new()),
                };
                div()
                    .flex()
                    .child(
                        Self::pane(
                            old,
                            left,
                            if left.is_some() {
                                Tone::Removed
                            } else {
                                Tone::Empty
                            },
                            &removed,
                            cx,
                        )
                        .flex_1()
                        .min_w_0(),
                    )
                    .child(
                        Self::pane(
                            new,
                            right,
                            if right.is_some() {
                                Tone::Added
                            } else {
                                Tone::Empty
                            },
                            &added,
                            cx,
                        )
                        .flex_1()
                        .min_w_0()
                        .border_l_1()
                        .border_color(c.border),
                    )
                    .into_any_element()
            }
            (Row::Same { old, new }, DiffLayout::Unified) => div()
                .flex()
                .child(Self::unified(
                    Some(old),
                    Some(new),
                    line(&self.new, Some(new)),
                    Tone::Same,
                    cx,
                ))
                .into_any_element(),
            (Row::Changed { old, new }, DiffLayout::Unified) => {
                let (text, tone) = match (old, new) {
                    (Some(old), _) => (line(&self.old, Some(old)), Tone::Removed),
                    (None, new) => (line(&self.new, new), Tone::Added),
                };
                div()
                    .flex()
                    .child(Self::unified(old, new, text, tone, cx))
                    .into_any_element()
            }
        }
    }

    fn unified(
        old: Option<usize>,
        new: Option<usize>,
        text: Option<&SharedString>,
        tone: Tone,
        cx: &App,
    ) -> Div {
        let c = cx.theme().colors;
        let number = |n: Option<usize>| {
            n.map_or_else(
                || " ".repeat(NUMBER_CHARS),
                |n| format!("{:>NUMBER_CHARS$}", n + 1),
            )
        };
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .h(px(ROW_HEIGHT))
            .overflow_hidden()
            .whitespace_nowrap()
            .when_some(Self::tint(tone, false, cx), gpui::Styled::bg)
            .child(
                div()
                    .flex_none()
                    .px_2()
                    .text_color(c.muted_foreground)
                    .child(format!("{} {}", number(old), number(new))),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(c.muted_foreground)
                    .child(match tone {
                        Tone::Added => "+",
                        Tone::Removed => "-",
                        _ => " ",
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl_1()
                    .children(text.map(|text| StyledText::new(text.clone()))),
            )
    }

    fn render_fold(&self, start: usize, len: usize, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.theme().colors;
        div()
            .id(("diff-fold", start))
            .debug_selector(move || format!("diff-fold-{start}"))
            .flex()
            .items_center()
            .gap_2()
            .h(px(ROW_HEIGHT))
            .px_3()
            .bg(c.muted.opacity(0.5))
            .text_color(c.muted_foreground)
            .cursor_pointer()
            .hover(move |s| s.bg(c.element_hover).text_color(c.accent_foreground))
            .on_click(cx.listener(move |this, _, _, cx| this.expand(start, cx)))
            .child(Icon::new(IconName::ChevronsUpDown).size_px(px(12.)))
            .child(format!(
                "{len} unchanged line{}",
                if len == 1 { "" } else { "s" }
            ))
            .into_any_element()
    }

    fn render_item(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        match self.items.get(ix).copied() {
            Some(Item::Row(row)) => {
                let current = self
                    .current
                    .is_some_and(|c| self.starts.get(c) == Some(&row));
                div()
                    .id(("diff-row", row))
                    .debug_selector(move || format!("diff-row-{row}"))
                    .w_full()
                    .when(current, |this| {
                        this.border_t_1().border_color(cx.theme().colors.ring)
                    })
                    .child(self.render_row(self.rows[row], cx))
                    .into_any_element()
            }
            Some(Item::Fold { start, len }) => self.render_fold(start, len, cx),
            None => div().h(px(ROW_HEIGHT)).into_any_element(),
        }
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let (deleted, added) = self.stats();
        let this = cx.entity();
        let layout = {
            let this = this.clone();
            ToggleGroup::new("diff-layout")
                .xsmall()
                .outline()
                .items([
                    ToggleItem::new("split").label("Split"),
                    ToggleItem::new("unified").label("Unified"),
                ])
                .value(Some(match self.layout {
                    DiffLayout::Split => "split",
                    DiffLayout::Unified => "unified",
                }))
                .on_change(move |value: &Option<SharedString>, _, cx| {
                    let layout = match value.as_deref() {
                        Some("unified") => DiffLayout::Unified,
                        _ => DiffLayout::Split,
                    };
                    this.update(cx, |this, cx| this.set_layout(layout, cx));
                })
        };
        let whitespace = {
            let this = this.clone();
            Toggle::new("diff-whitespace")
                .xsmall()
                .label("Ignore whitespace")
                .pressed(self.ignore_whitespace)
                .on_change(move |on, _, cx| {
                    let on = *on;
                    this.update(cx, |this, cx| this.set_ignore_whitespace(on, cx));
                })
        };
        let step = |id: &'static str, icon: IconName, tip: &'static str, forward: bool| {
            let this = this.clone();
            Button::new(id)
                .xsmall()
                .ghost()
                .icon(icon)
                .tooltip(tip)
                .disabled(self.starts.is_empty())
                .on_click(move |_, _, cx| {
                    this.update(cx, |this, cx| {
                        if forward {
                            this.next_change(cx);
                        } else {
                            this.prev_change(cx);
                        }
                    });
                })
        };
        let position = match (self.current, self.starts.len()) {
            (_, 0) => "No changes".to_owned(),
            (Some(ix), count) => format!("{} of {count}", ix + 1),
            (None, count) => format!("{count} change{}", if count == 1 { "" } else { "s" }),
        };
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .h(px(32.))
            .px_2()
            .border_b_1()
            .border_color(c.border)
            .child(div().text_color(c.chart_2).child(format!("+{added}")))
            .child(div().text_color(c.destructive).child(format!("-{deleted}")))
            .child(
                div()
                    .flex_1()
                    .text_color(c.muted_foreground)
                    .child(position),
            )
            .child(step(
                "diff-prev",
                IconName::ArrowUp,
                "Previous change",
                false,
            ))
            .child(step("diff-next", IconName::ArrowDown, "Next change", true))
            .child(whitespace)
            .child(layout)
    }
}

impl Render for DiffView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        let split = self.layout == DiffLayout::Split;
        let body: AnyElement = if self.starts.is_empty() {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(c.muted_foreground)
                .child(if self.old.is_empty() && self.new.is_empty() {
                    "Nothing to compare"
                } else {
                    "No differences"
                })
                .into_any_element()
        } else {
            VirtualList::new(
                ("diff-rows", cx.entity_id()),
                self.items.len(),
                cx.processor(|this, range: Range<usize>, _, cx| {
                    range.map(|ix| this.render_item(ix, cx)).collect()
                }),
            )
            .track_scroll(&self.scroll)
            .into_any_element()
        };
        let title = |text: SharedString| {
            div()
                .flex_1()
                .min_w_0()
                .px_3()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_color(c.muted_foreground)
                .child(text)
        };
        div()
            .id(("diff-view", cx.entity_id()))
            .font_family(cx.theme().mono_font_family.clone())
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &NextChange, _, cx| this.next_change(cx)))
            .on_action(cx.listener(|this, _: &PreviousChange, _, cx| this.prev_change(cx)))
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_ring(cx)
            .bg(c.background)
            .text_size(theme.metrics.font_size_sm)
            .text_color(c.foreground)
            .child(self.render_header(cx))
            .when(split, |this| {
                this.child(
                    div()
                        .flex_none()
                        .flex()
                        .items_center()
                        .h(px(ROW_HEIGHT + 4.))
                        .border_b_1()
                        .border_color(c.border)
                        .child(title(self.old_title.clone()))
                        .child(
                            title(self.new_title.clone())
                                .border_l_1()
                                .border_color(c.border),
                        ),
                )
            })
            .child(body)
    }
}
