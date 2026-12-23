//! Value viewer: one cell's value in full, as the kind of value it is.

mod bytes;
mod detect;
mod json;
mod json_text;
mod select;
#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, App, ClipboardItem, Context, Entity, HighlightStyle, Image, ImageFormat,
    IntoElement, ObjectFit, Render, SharedString, StyledText, Window, div, img, prelude::*, px,
};

pub use self::detect::{DEFAULT_CELL, NULL_CELL, ValueKind, detect};
pub use self::json::pretty as pretty_json;
pub use self::json_text::JsonText;
pub use self::select::TextSelection;
pub(crate) use self::select::init;
use self::{
    bytes::{
        ImageKind, ROW_BYTES, ascii_text, hex_literal, hex_text, human_size, image_kind,
        offset_text, parse_hex, row, row_count,
    },
    json::Token,
    select::Lines,
};
use super::{Badge, BadgeVariant, Button, Toggle, VariableList, VariableListState, VirtualList};
use crate::{icon::IconName, styled::Sizable, theme::ActiveTheme};

const LINE_HEIGHT: f32 = 20.;
const MAX_SHOWN: usize = 2 * 1024 * 1024;
/**
 * Longer lines are split into rows of this many characters: shaping one
 * huge line every frame would stall the window.
 */
const MAX_LINE_CHARS: usize = 4000;
/// `None` for a cut image (`cut` bytes not read), which would not decode.
fn image_of(bytes: &[u8], cut: usize) -> Option<Arc<Image>> {
    image_from((cut == 0).then(|| bytes.to_vec())?)
}

/// `bytes` as an image gpui draws, when they are one it knows.
pub(crate) fn image_from(bytes: Vec<u8>) -> Option<Arc<Image>> {
    let format = match image_kind(&bytes)? {
        ImageKind::Png => ImageFormat::Png,
        ImageKind::Jpeg => ImageFormat::Jpeg,
        ImageKind::Gif => ImageFormat::Gif,
        ImageKind::Webp => ImageFormat::Webp,
        ImageKind::Bmp => ImageFormat::Bmp,
        ImageKind::Tiff => ImageFormat::Tiff,
        ImageKind::Ico => ImageFormat::Ico,
        ImageKind::Svg => ImageFormat::Svg,
    };
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

const IMAGE_HEIGHT: f32 = 240.;

const MAX_BYTES: usize = 8 * 1024 * 1024;

struct Line {
    text: SharedString,
    /// Colored stretches, sorted; empty for plain text.
    tokens: Vec<(Range<usize>, Token)>,
    /// The next one goes on with this line, too long for one row.
    continues: bool,
}

/// The index of the longest line, which sets the sideways scroll (monospace, so chars measure it).
fn widest(lines: &[Line]) -> usize {
    lines
        .iter()
        .enumerate()
        .max_by_key(|(_, line)| line.text.chars().count())
        .map_or(0, |(ix, _)| ix)
}

enum Content {
    /// Nothing to list: NULL or an empty string.
    None,
    Lines(Rc<[Line]>),
    Bytes(Rc<[u8]>),
}

/**
 * Shows the full value of a cell. Stateful: create with `cx.new` and
 * give it values with [`Self::set_value`], for instance when a table's
 * cell cursor moves.
 *
 * - [`NULL_CELL`] shows as NULL, and the empty string as such.
 * - JSON is re-indented and colored (a toggle shows it as written), its
 *   objects and arrays folding from a chevron beside each, long
 *   text wraps (a toggle turns that off), and hex literals (`\x89504e47…`)
 *   show as a hex dump.
 * - Text, or a dump's hex, is selected with the mouse (a double click takes a word, a triple
 *   one the line) or Select All, and copied with Copy.
 * - Only visible lines render. Values past 2 MB are cut, and lines past
 *   4,000 characters split into several rows.
 *
 * ```ignore
 * let viewer = cx.new(ValueView::new);
 * viewer.update(cx, |v, cx| v.set_value(cell_text, cx));
 * ```
 */
pub struct ValueView {
    raw: SharedString,
    forced: Option<ValueKind>,
    kind: ValueKind,
    content: Content,
    pretty: bool,
    wrap: bool,
    cut: usize,
    /**
     * Set by [`Self::set_text`]: the value is text, so hex in it is no
     * bytes.
     */
    text_only: bool,
    image: Option<Arc<Image>>,
    /**
     * For each line of pretty JSON, the line closing the block it opens
     * (see `json::blocks`); empty where nothing folds.
     */
    closes: Vec<Option<usize>>,
    folded: BTreeSet<usize>,
    /// The lines listed: all of them but those inside folded blocks.
    rows: Vec<usize>,
    /// The longest line, found once as the lines change.
    widest: usize,
    scroll: super::VirtualListScrollHandle,
    list: VariableListState,
    selection: Entity<TextSelection>,
}

impl ValueView {
    /// A viewer with no value (empty).
    #[must_use]
    pub fn new(cx: &mut Context<Self>) -> Self {
        let selection = cx.new(TextSelection::new);
        cx.observe(&selection, |_, _, cx| cx.notify()).detach();
        Self {
            raw: SharedString::default(),
            forced: None,
            kind: ValueKind::Text,
            content: Content::None,
            pretty: true,
            wrap: true,
            cut: 0,
            text_only: false,
            image: None,
            closes: Vec::new(),
            folded: BTreeSet::new(),
            rows: Vec::new(),
            widest: 0,
            scroll: super::VirtualListScrollHandle::new(),
            list: VariableListState::new(0),
            selection,
        }
    }

    /// Sets the initial value (builder form of [`Self::set_value`]).
    #[must_use]
    pub fn value(mut self, value: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        self.raw = value.into();
        self.rebuild(cx);
        self
    }

    /// The value shown.
    #[must_use]
    pub fn current(&self) -> &str {
        &self.raw
    }

    /// How the value is shown.
    #[must_use]
    pub fn kind(&self) -> ValueKind {
        self.kind
    }

    /// Whether wrapped (see [`Self::set_wrap`]).
    #[must_use]
    pub fn is_wrapped(&self) -> bool {
        self.wrap
    }

    /// Whether JSON shows re-indented.
    #[must_use]
    pub fn is_pretty(&self) -> bool {
        self.pretty
    }

    /**
     * Shows `value`, from its top. The kind is guessed unless set with
     * [`Self::set_kind`].
     */
    pub fn set_value(&mut self, value: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.raw = value.into();
        self.text_only = false;
        self.rebuild(cx);
        cx.notify();
    }

    /**
     * Shows `value` in place of the one shown, as a live page reads again:
     * scrolled where it was, the blocks folded on the same lines still
     * folded, the text selected still so wherever it moved. The value shown already changes nothing.
     */
    pub fn replace_value(&mut self, value: impl Into<SharedString>, cx: &mut Context<Self>) {
        let value = value.into();
        if value == self.raw && !self.text_only {
            return;
        }
        let (top, y) = (self.list.top(), self.scroll.offset_y());
        let folded = std::mem::take(&mut self.folded);
        let held = self.selection.read(cx).held();
        self.set_value(value, cx);
        self.selection
            .update(cx, |selection, _| selection.keep(held));
        self.folded = folded
            .into_iter()
            .filter(|&line| self.closes.get(line).copied().flatten().is_some())
            .collect();
        self.refold();
        self.list.set_top(top);
        self.scroll.set_offset_y(y);
    }

    /**
     * Shows `text`, a value known to be text: JSON, numbers and the like
     * are still told, but `\x…` is never taken for bytes. The text shown
     * already changes nothing.
     */
    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        if self.text_only && self.raw == text {
            return;
        }
        self.raw = text;
        self.text_only = true;
        self.rebuild(cx);
        cx.notify();
    }

    /**
     * Whether `bytes` are a picture it draws (PNG, JPEG, GIF, WebP, BMP,
     * TIFF, ICO or SVG), told by their first bytes: a caller may show
     * such bytes with [`Self::set_bytes`] even when they read as text,
     * as an SVG does.
     */
    #[must_use]
    pub fn draws_image(bytes: &[u8]) -> bool {
        image_kind(bytes).is_some()
    }

    /**
     * Shows `bytes` as they are, without writing them out as hex text
     * first: past the first 8 MiB they are counted, not read. The bytes
     * shown already change nothing.
     */
    pub fn set_bytes(&mut self, mut bytes: Vec<u8>, cx: &mut Context<Self>) {
        let cut = bytes.len().saturating_sub(MAX_BYTES);
        bytes.truncate(MAX_BYTES);
        if cut == self.cut && matches!(&self.content, Content::Bytes(shown) if **shown == *bytes) {
            return;
        }
        self.cut = cut;
        // The text Copy gives (and a later rebuild reads): the bytes shown.
        self.raw = hex_literal(&bytes).into();
        self.text_only = false;
        self.kind = ValueKind::Bytes;
        self.image = image_of(&bytes, self.cut);
        self.content = Content::Bytes(bytes.into());
        self.select_from_content(cx);
        self.closes.clear();
        self.folded.clear();
        self.rows.clear();
        self.list.reset(self.line_count());
        self.scroll.scroll_to_item_top(0);
        cx.notify();
    }

    /**
     * Shows values as `kind`, or guesses again with `None`. Use it when the
     * column's type is known (a JSON column that holds a scalar).
     */
    pub fn set_kind(&mut self, kind: Option<ValueKind>, cx: &mut Context<Self>) {
        self.forced = kind;
        self.rebuild(cx);
        cx.notify();
    }

    /// Wraps long lines (default) or lets them run off the edge.
    pub fn set_wrap(&mut self, wrap: bool, cx: &mut Context<Self>) {
        self.wrap = wrap;
        cx.notify();
    }

    /// Shows JSON re-indented (default) or as written.
    pub fn set_pretty(&mut self, pretty: bool, cx: &mut Context<Self>) {
        self.pretty = pretty;
        self.rebuild(cx);
        cx.notify();
    }

    /// Lines listed (rows of text, or of the hex dump).
    #[must_use]
    pub fn line_count(&self) -> usize {
        match &self.content {
            Content::None => 0,
            Content::Lines(_) => self.rows.len(),
            Content::Bytes(bytes) => row_count(bytes.len()),
        }
    }

    /**
     * Folds the block line `line` opens, or unfolds it; a line opening
     * none changes nothing.
     */
    pub fn toggle_fold(&mut self, line: usize, cx: &mut Context<Self>) {
        let Some(close) = self.closes.get(line).copied().flatten() else {
            return;
        };
        let folding = !self.folded.remove(&line);
        if folding {
            self.folded.insert(line);
        }
        // Inside a folded block, it isn't listed: only its state changes.
        let Ok(at) = self.rows.binary_search(&line) else {
            cx.notify();
            return;
        };
        /*
         * Only the block's rows change, after its opening one (redrawn for
         * its summary): splicing them keeps the list where it is scrolled.
         */
        let inner = at + 1..self.rows.partition_point(|&row| row <= close);
        let shown = if folding {
            Vec::new()
        } else {
            self.visible(line + 1, close)
        };
        let (removed, added) = (inner.len(), shown.len());
        self.rows.splice(inner, shown);
        self.list.splice(at..at + 1 + removed, 1 + added);
        cx.notify();
    }

    /// The lines from `from` to `to` (both included) outside folded blocks.
    fn visible(&self, from: usize, to: usize) -> Vec<usize> {
        let mut rows = Vec::new();
        let mut ix = from;
        while ix <= to {
            rows.push(ix);
            ix = match self.closes.get(ix).copied().flatten() {
                Some(close) if self.folded.contains(&ix) => close + 1,
                _ => ix + 1,
            };
        }
        rows
    }

    /// Whether the block line `line` opens is folded.
    #[must_use]
    pub fn is_folded(&self, line: usize) -> bool {
        self.folded.contains(&line)
    }

    fn refold(&mut self) {
        self.list_rows();
        self.list.reset(self.rows.len());
    }

    fn list_rows(&mut self) {
        let count = match &self.content {
            Content::Lines(lines) => lines.len(),
            _ => 0,
        };
        self.rows = match count {
            0 => Vec::new(),
            n => self.visible(0, n - 1),
        };
    }

    fn rebuild(&mut self, cx: &mut Context<Self>) {
        self.kind = self.forced.unwrap_or_else(|| match detect(&self.raw) {
            ValueKind::Bytes if self.text_only => ValueKind::Text,
            kind => kind,
        });
        self.cut = 0;
        self.image = None;
        self.closes.clear();
        self.folded.clear();
        self.content = match self.kind {
            ValueKind::Null => Content::None,
            ValueKind::Bytes => match parse_hex(&self.raw) {
                Some(mut bytes) => {
                    if bytes.len() > MAX_BYTES {
                        self.cut = bytes.len() - MAX_BYTES;
                        bytes.truncate(MAX_BYTES);
                    }
                    self.image = image_of(&bytes, self.cut);
                    Content::Bytes(bytes.into())
                }
                None => self.text_lines(false),
            },
            ValueKind::Json => self.text_lines(true),
            _ => self.text_lines(false),
        };
        self.select_from_content(cx);
        self.refold();
        self.scroll.scroll_to_item_top(0);
    }

    /// The text to select from follows the content.
    fn select_from_content(&mut self, cx: &mut Context<Self>) {
        let lines = match &self.content {
            Content::None => Lines::Text(Rc::new([])),
            Content::Lines(lines) => {
                self.widest = widest(lines);
                Lines::Text(lines.clone())
            }
            Content::Bytes(bytes) => Lines::Hex(bytes.clone()),
        };
        self.selection
            .update(cx, |selection, _| selection.set_lines(lines));
    }

    fn text_lines(&mut self, json: bool) -> Content {
        let (text, cut) = shown(&self.raw);
        self.cut = cut;
        if self.raw.is_empty() {
            return Content::None;
        }
        let pretty = (json && self.pretty && cut == 0)
            .then(|| json::pretty(text))
            .flatten();
        let text = pretty.as_deref().unwrap_or(text);
        let colored = json && cut == 0 && (pretty.is_some() || json::pretty(text).is_some());
        let mut lines = Vec::new();
        // Each line's first and last row, as long lines split into several.
        let mut spans: Vec<(usize, usize)> = Vec::new();
        for line in text.lines() {
            let parts = split_long(line);
            spans.push((lines.len(), lines.len() + parts.len().saturating_sub(1)));
            // Colored as one line, so a string split over rows stays one.
            let whole = if colored {
                json::tokens(line)
            } else {
                Vec::new()
            };
            let mut at = 0;
            let last = parts.len() - 1;
            for (ix, part) in parts.into_iter().enumerate() {
                let span = at..at + part.len();
                let tokens = whole
                    .iter()
                    .filter(|(range, _)| range.start < span.end && range.end > span.start)
                    .map(|(range, token)| {
                        (
                            range.start.max(span.start) - at..range.end.min(span.end) - at,
                            *token,
                        )
                    })
                    .collect();
                at = span.end;
                lines.push(Line {
                    text: part.to_owned().into(),
                    tokens,
                    continues: ix < last,
                });
            }
        }
        /*
         * Pretty JSON folds by its blocks, paired on whole lines: a block
         * opens on its line's last row and closes on its closer's first.
         */
        if pretty.is_some() {
            let whole: Vec<&str> = text.lines().collect();
            self.closes = vec![None; lines.len()];
            for (open, close) in json::blocks(&whole).into_iter().enumerate() {
                let rows = close.and_then(|close| Some((spans.get(open)?.1, spans.get(close)?.0)));
                if let Some((open, close)) = rows
                    && let Some(slot) = self.closes.get_mut(open)
                {
                    *slot = Some(close);
                }
            }
        }
        Content::Lines(lines.into())
    }

    fn render_line(&self, ix: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Content::Lines(lines) = &self.content else {
            return div().into_any_element();
        };
        let line_ix = self.rows.get(ix).copied().unwrap_or(ix);
        let Some(line) = lines.get(line_ix) else {
            return div().h(px(LINE_HEIGHT)).into_any_element();
        };
        let c = cx.theme().colors;
        let close = self.closes.get(line_ix).copied().flatten();
        let folded = close.filter(|_| self.folded.contains(&line_ix));
        // The fold's chevron, in a margin every line keeps while JSON folds.
        let gutter = (!self.closes.is_empty()).then(|| {
            div()
                .id(("fold", line_ix))
                .debug_selector(move || format!("value-fold-{line_ix}"))
                .flex_none()
                /*
                 * Wider than the left inset it takes the place of, so the
                 * chevron stands clear of the text.
                 */
                .w(px(LINE_HEIGHT))
                .flex()
                .justify_center()
                .text_color(c.muted_foreground)
                .when(close.is_some(), |this| {
                    this.cursor_pointer()
                        .hover(|style| style.text_color(c.foreground))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_fold(line_ix, cx)))
                        .child(
                            crate::icon::Icon::new(if folded.is_some() {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            })
                            .xsmall(),
                        )
                })
        });
        let mut summary = folded.and_then(|close| {
            let closer = lines.get(close)?.text.trim();
            let hidden = close - line_ix - 1;
            Some(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .text_color(c.muted_foreground)
                    .child(format!(
                        " \u{2026} {closer}  {hidden} line{}",
                        if hidden == 1 { "" } else { "s" }
                    )),
            )
        });
        let text = json_text::styled(line.text.clone(), &line.tokens, cx);
        let text = TextSelection::line(&self.selection, line_ix, text, window, cx);
        div()
            .debug_selector(move || format!("value-line-{ix}"))
            // Unwrapped, a row is as wide as its text, at least the view's.
            .map(|this| {
                if self.wrap {
                    this.w_full()
                } else {
                    this.min_w_full()
                }
            })
            .min_h(px(LINE_HEIGHT))
            /*
             * Text starts past the chevron margin in every kind, so a value
             * reads at the same place as JSON or as text.
             */
            .pr_3()
            .when(gutter.is_none(), |this| this.pl(px(LINE_HEIGHT)))
            .flex()
            .items_center()
            .children(gutter)
            .map(|this| {
                if self.wrap {
                    this.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            /*
                             * `min_w_0`: a word longer than the row (escaped
                             * JSON has no spaces) breaks instead of running off.
                             */
                            .child(
                                text.debug_selector(move || format!("value-text-{ix}"))
                                    .min_w_0()
                                    .max_w_full(),
                            )
                            .children(summary.take()),
                    )
                } else {
                    this.whitespace_nowrap().child(text)
                }
            })
            .children(summary)
            .into_any_element()
    }

    fn render_hex_row(&self, ix: usize, window: &Window, cx: &App) -> AnyElement {
        let Content::Bytes(bytes) = &self.content else {
            return div().into_any_element();
        };
        let c = cx.theme().colors;
        let chunk = row(bytes, ix);
        div()
            .debug_selector(move || format!("value-row-{ix}"))
            .w_full()
            .h(px(LINE_HEIGHT))
            .px_3()
            .flex()
            .items_center()
            .gap_3()
            .whitespace_nowrap()
            .child(div().text_color(c.muted_foreground).child(offset_text(ix)))
            .child(TextSelection::line(
                &self.selection,
                ix,
                StyledText::new(hex_text(chunk)),
                window,
                cx,
            ))
            .child(div().text_color(c.muted_foreground).child(format!(
                "|{:<width$}|",
                ascii_text(chunk),
                width = ROW_BYTES
            )))
            .into_any_element()
    }

    fn render_header(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let this = cx.entity();
        let size = match (&self.content, self.kind) {
            (_, ValueKind::Null) => String::new(),
            (Content::Bytes(bytes), _) => human_size(bytes.len() + self.cut),
            (Content::Lines(lines), _) => format!(
                "{} · {} line{}",
                human_size(self.raw.len()),
                lines.len(),
                if lines.len() == 1 { "" } else { "s" }
            ),
            (Content::None, _) => "empty".into(),
        };
        let textual = matches!(self.content, Content::Lines(_));
        let copy_text: SharedString = if self.kind == ValueKind::Null {
            "NULL".into()
        } else {
            self.raw.clone()
        };
        div()
            .debug_selector(|| "value-header".into())
            .flex_none()
            .flex()
            .items_center()
            .gap_2()
            .h(px(32.))
            .px_2()
            .border_b_1()
            .border_color(c.border)
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .child(Badge::new(self.kind.label()).variant(BadgeVariant::Secondary)),
            )
            // In a narrow panel the size gives way, so the buttons stay.
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(c.muted_foreground)
                    .child(size),
            )
            .when(self.kind == ValueKind::Json, |this_| {
                let view = this.clone();
                this_.child(
                    Toggle::new("value-pretty")
                        .xsmall()
                        .label("Format")
                        .pressed(self.pretty)
                        .on_change(move |on, _, cx| {
                            let on = *on;
                            view.update(cx, |view, cx| view.set_pretty(on, cx));
                        }),
                )
            })
            .when(textual, |this_| {
                let view = this.clone();
                this_.child(
                    Toggle::new("value-wrap")
                        .xsmall()
                        .label("Wrap")
                        .pressed(self.wrap)
                        .on_change(move |on, _, cx| {
                            let on = *on;
                            view.update(cx, |view, cx| view.set_wrap(on, cx));
                        }),
                )
            })
            .child(
                Button::new("value-copy")
                    .xsmall()
                    .ghost()
                    .icon(IconName::Copy)
                    .tooltip("Copy the value")
                    .on_click(move |_, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(copy_text.to_string()));
                    }),
            )
    }

    /// What holds the lines: selects them, scrolling as a drag leaves it.
    fn text_area(&self, cx: &mut Context<Self>) -> gpui::Div {
        let view = cx.weak_entity();
        let scroll = move |by, cx: &mut App| {
            view.update(cx, |view, cx| {
                view.list.scroll_by(by);
                view.scroll.set_offset_y(view.scroll.offset_y() - by);
                cx.notify();
            })
            .ok();
        };
        TextSelection::area(&self.selection, scroll, cx)
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
    }

    fn render_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let c = cx.theme().colors;
        let note = |text: &'static str| {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(c.muted_foreground)
                .child(text)
                .into_any_element()
        };
        match &self.content {
            Content::None if self.kind == ValueKind::Null => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .italic()
                .text_color(c.muted_foreground)
                .child("NULL")
                .into_any_element(),
            Content::None => note("(empty string)"),
            Content::Lines(_) => {
                let list = if self.wrap {
                    VariableList::new(
                        &self.list,
                        cx.processor(|this, ix, window, cx| this.render_line(ix, window, cx)),
                    )
                    .flex_1()
                    .into_any_element()
                } else {
                    VirtualList::new(
                        "value-lines",
                        self.rows.len(),
                        cx.processor(|this, range: Range<usize>, window, cx| {
                            range.map(|ix| this.render_line(ix, window, cx)).collect()
                        }),
                    )
                    .horizontal_scroll(self.widest)
                    .track_scroll(&self.scroll)
                    .into_any_element()
                };
                self.text_area(cx).child(list).into_any_element()
            }
            Content::Bytes(bytes) => {
                let dump = VirtualList::new(
                    "value-bytes",
                    row_count(bytes.len()),
                    cx.processor(|this, range: Range<usize>, window, cx| {
                        range
                            .map(|ix| this.render_hex_row(ix, window, cx))
                            .collect()
                    }),
                )
                .track_scroll(&self.scroll);
                let dump = self.text_area(cx).child(dump);
                match &self.image {
                    Some(image) => div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .justify_center()
                                .p_2()
                                .border_b_1()
                                .border_color(c.border)
                                .child(
                                    img(image.clone())
                                        .max_w_full()
                                        .max_h(px(IMAGE_HEIGHT))
                                        .object_fit(ObjectFit::Contain),
                                ),
                        )
                        .child(dump)
                        .into_any_element(),
                    None => dump.into_any_element(),
                }
            }
        }
    }
}

/**
 * A cell's text as a grid shows it: NULL and [`DEFAULT_CELL`] muted, line breaks as `⏎`
 * so a cell stays on its row, text wider than the cell ending in `…`.
 */
pub(crate) fn cell_text(value: SharedString, cx: &App) -> AnyElement {
    let text = div().min_w_0().truncate();
    if value == NULL_CELL {
        return text
            .italic()
            .text_color(cx.theme().colors.muted_foreground)
            .child("NULL")
            .into_any_element();
    }
    if value == DEFAULT_CELL {
        return muted_word(text, "DEFAULT", cx);
    }
    match shown_line(&value) {
        Cow::Owned(line) => text.child(line),
        Cow::Borrowed(_) => text.child(value),
    }
    .into_any_element()
}

/**
 * [`cell_text`] with each place `found` is in it (ignoring case) marked
 * in the theme's search colour: what a grid's find matched.
 */
pub(crate) fn cell_text_found(value: SharedString, found: &str, cx: &App) -> AnyElement {
    if value == NULL_CELL || value == DEFAULT_CELL {
        return cell_text(value, cx);
    }
    let line = shown_line(&value);
    let ranges = found_ranges(&line, found);
    if ranges.is_empty() {
        return cell_text(value, cx);
    }
    let style = HighlightStyle {
        background_color: Some(cx.theme().syntax.search_match),
        ..HighlightStyle::default()
    };
    let text = StyledText::new(SharedString::from(line.into_owned()))
        .with_highlights(ranges.into_iter().map(|range| (range, style)));
    div().min_w_0().truncate().child(text).into_any_element()
}

/**
 * Where `needle` is in `haystack`, ignoring case, each place once (not
 * overlapping), as byte ranges of `haystack`.
 */
pub(crate) fn found_ranges(haystack: &str, needle: &str) -> Vec<Range<usize>> {
    if needle.is_empty() {
        return Vec::new();
    }
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let mut ranges = Vec::new();
    let mut from = 0;
    for (start, _) in haystack.char_indices() {
        if start < from {
            continue;
        }
        let mut rest = haystack[start..].char_indices();
        let mut end = None;
        for wanted in needle.chars() {
            match rest.next() {
                Some((_, got)) if same(got, wanted) => {}
                _ => {
                    end = None;
                    break;
                }
            }
            end = Some(
                rest.clone()
                    .next()
                    .map_or(haystack.len(), |(at, _)| start + at),
            );
        }
        if let Some(end) = end {
            ranges.push(start..end);
            from = end;
        }
    }
    ranges
}

/// A marker word in place of a value, muted so it can't be taken for text.
pub(crate) fn muted_word(text: gpui::Div, word: &'static str, cx: &App) -> AnyElement {
    text.text_color(cx.theme().colors.muted_foreground)
        .child(word)
        .into_any_element()
}

/**
 * The one line [`cell_text`] draws for `value`: `NULL` for NULL, line
 * breaks as ` ⏎ `. Whatever measures a cell (fitting a column) measures
 * this, so the width matches what is drawn.
 */
pub(crate) fn shown_line(value: &str) -> Cow<'_, str> {
    if value == NULL_CELL {
        return Cow::Borrowed("NULL");
    }
    if value == DEFAULT_CELL {
        return Cow::Borrowed("DEFAULT");
    }
    if value.contains(['\n', '\r']) {
        return Cow::Owned(value.replace("\r\n", "\n").replace(['\n', '\r'], " ⏎ "));
    }
    Cow::Borrowed(value)
}

/// The part of `text` that is shown, and how many bytes were cut.
fn shown(text: &str) -> (&str, usize) {
    if text.len() <= MAX_SHOWN {
        return (text, 0);
    }
    let mut end = MAX_SHOWN;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    (&text[..end], text.len() - end)
}

fn split_long(line: &str) -> Vec<&str> {
    if line.len() <= MAX_LINE_CHARS {
        return vec![line];
    }
    let mut parts = Vec::new();
    let mut rest = line;
    while !rest.is_empty() {
        let end = rest
            .char_indices()
            .nth(MAX_LINE_CHARS)
            .map_or(rest.len(), |(at, _)| at);
        let (head, tail) = rest.split_at(end);
        parts.push(head);
        rest = tail;
    }
    parts
}

impl Render for ValueView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        let cut = self.cut;
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(c.background)
            .text_size(theme.metrics.font_size_sm)
            .font_family(theme.mono_font_family.clone())
            .text_color(c.foreground)
            .child(self.render_header(cx))
            .child(self.render_body(cx))
            .when(cut > 0, |this| {
                this.child(
                    div()
                        .flex_none()
                        .px_3()
                        .py_1()
                        .border_t_1()
                        .border_color(c.border)
                        .text_color(c.muted_foreground)
                        .child(format!("{} not shown", human_size(cut))),
                )
            })
    }
}
