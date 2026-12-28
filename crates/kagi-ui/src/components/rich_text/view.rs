/*!
 * Rendering, toolbar, link bar, mouse handling and the platform text
 * input (IME) handler.
 */

use std::{cell::Cell, ops::Range, rc::Rc};

use gpui::{
    AnyElement, Bounds, Context, CursorStyle, ElementInputHandler, EntityInputHandler, Focusable,
    FontStyle, FontWeight, Hsla, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, Render, ScrollHandle, SharedString, StrikethroughStyle,
    StyledText, TextLayout, TextRun, UTF16Selection, UnderlineStyle, Window, canvas, div, fill,
    font, point, prelude::*, px, size,
};

use super::{
    Block, BlockKind, CloseLink, EditLink, KEY_CONTEXT, LINK_CONTEXT, LinkEditor, Mark, Pos,
    RichTextEditor, RichTextEvent, RowLayout, Selection, doc::EditKind,
};
use crate::{
    Icon, IconName,
    components::{
        Button, InputEvent, Select, SelectItem, Separator, TextInput, Toggle,
        editor::CodeColors,
        input::text::{range_from_utf16, range_to_utf16},
    },
    styled::{FocusRingExt, ScrollContainExt, Sizable, StyledExt},
    theme::{ActiveTheme, Radius, Theme, ThemeColors},
};

const LINE_HEIGHT: f32 = 1.6;
const INDENT: Pixels = px(24.);
const CARET_WIDTH: Pixels = px(2.);
const NEWLINE_WIDTH: Pixels = px(6.);

const BLOCK_ITEMS: [(&str, &str); 6] = [
    ("paragraph", "Text"),
    ("h1", "Heading 1"),
    ("h2", "Heading 2"),
    ("h3", "Heading 3"),
    ("quote", "Quote"),
    ("code", "Code block"),
];

fn kind_value(kind: BlockKind) -> Option<&'static str> {
    Some(match kind {
        BlockKind::Paragraph => "paragraph",
        BlockKind::Heading(1) => "h1",
        BlockKind::Heading(2) => "h2",
        BlockKind::Heading(_) => "h3",
        BlockKind::Quote => "quote",
        BlockKind::Code => "code",
        _ => return None,
    })
}

fn value_kind(value: &str) -> BlockKind {
    match value {
        "h1" => BlockKind::Heading(1),
        "h2" => BlockKind::Heading(2),
        "h3" => BlockKind::Heading(3),
        "quote" => BlockKind::Quote,
        "code" => BlockKind::Code,
        _ => BlockKind::Paragraph,
    }
}

fn keys(mac: &str, other: &str) -> String {
    if cfg!(target_os = "macos") {
        mac.to_string()
    } else {
        other.to_string()
    }
}

struct BlockPaint {
    ix: usize,
    layout: TextLayout,
    /**
     * Selected byte range and whether the selection runs on past the
     * block's end (drawn as a small line-break box).
     */
    selected: Option<(Range<usize>, bool)>,
    caret: Option<usize>,
    show_caret: bool,
    autoscroll: Rc<Cell<bool>>,
    scroll: ScrollHandle,
    rows: Rc<std::cell::RefCell<Vec<Option<RowLayout>>>>,
    selection_color: Hsla,
    caret_color: Hsla,
}

impl BlockPaint {
    fn paint(self, window: &mut Window) {
        if let Some(row) = self.rows.borrow_mut().get_mut(self.ix) {
            *row = Some(RowLayout::Text(self.layout.clone()));
        }
        let layout = &self.layout;
        let line = layout.line_height();
        if let Some((range, extends)) = &self.selected {
            for rect in selection_rects(layout, range, *extends) {
                window.paint_quad(fill(rect, self.selection_color));
            }
        }
        if let Some(offset) = self.caret
            && let Some(at) = layout.position_for_index(offset)
        {
            let rect = Bounds::new(at, size(CARET_WIDTH, line));
            if self.show_caret {
                window.paint_quad(fill(rect, self.caret_color));
            }
            if self.autoscroll.replace(false) {
                scroll_into_view(&self.scroll, rect, window);
            }
        }
    }
}

/// The boxes behind `range` of a laid out text, a row each; `extends` past its line break.
pub(crate) fn selection_rects(
    layout: &TextLayout,
    range: &Range<usize>,
    extends: bool,
) -> Vec<Bounds<Pixels>> {
    let (Some(start), Some(end)) = (
        layout.position_for_index(range.start),
        layout.position_for_index(range.end),
    ) else {
        return Vec::new();
    };
    let line = layout.line_height();
    let bounds = layout.bounds();
    let tail = if extends { NEWLINE_WIDTH } else { Pixels::ZERO };
    let rect = |left: Pixels, right: Pixels, top: Pixels| {
        Bounds::new(
            point(left, top),
            size((right - left).max(Pixels::ZERO), line),
        )
    };
    if start.y == end.y {
        return vec![rect(start.x, end.x + tail, start.y)];
    }
    let mut rects = vec![rect(start.x, bounds.right(), start.y)];
    let mut y = start.y + line;
    while y < end.y {
        rects.push(rect(bounds.left(), bounds.right(), y));
        y += line;
    }
    rects.push(rect(bounds.left(), end.x + tail, end.y));
    rects
}

fn scroll_into_view(handle: &ScrollHandle, rect: Bounds<Pixels>, window: &mut Window) {
    let view = handle.bounds();
    let margin = px(8.);
    let mut offset = handle.offset();
    let before = offset;
    if rect.top() - margin < view.top() {
        offset.y += view.top() - (rect.top() - margin);
    } else if rect.bottom() + margin > view.bottom() {
        offset.y -= rect.bottom() + margin - view.bottom();
    }
    offset.y = offset.y.min(Pixels::ZERO).max(-handle.max_offset().y);
    if offset != before {
        handle.set_offset(offset);
        // A notify during paint is dropped; draw again next frame.
        window.on_next_frame(|window, _| window.refresh());
    }
}

fn text_runs(
    block: &Block,
    theme: &Theme,
    weight: FontWeight,
    color: Hsla,
    strike_all: bool,
    marked: Option<Range<usize>>,
    c: &ThemeColors,
) -> Vec<TextRun> {
    let mut runs: Vec<TextRun> = block
        .runs()
        .map(|(range, style)| {
            let mut font = font(if style.code {
                theme.mono_font_family.clone()
            } else {
                theme.font_family.clone()
            });
            font.weight = if style.bold { FontWeight::BOLD } else { weight };
            font.style = if style.italic {
                FontStyle::Italic
            } else {
                FontStyle::Normal
            };
            let underline = (style.underline || style.link.is_some()).then_some(UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            });
            TextRun {
                len: range.len(),
                font,
                color: if style.link.is_some() {
                    c.primary
                } else {
                    color
                },
                background_color: style.code.then_some(c.muted),
                underline,
                strikethrough: (style.strike || strike_all).then_some(StrikethroughStyle {
                    thickness: px(1.),
                    color: None,
                }),
            }
        })
        .collect();
    // Underline the IME composition.
    if let Some(marked) = marked.filter(|marked| !marked.is_empty()) {
        let mut split = Vec::with_capacity(runs.len() + 2);
        let mut start = 0;
        for run in runs {
            let end = start + run.len;
            let cuts = [
                start,
                marked.start.clamp(start, end),
                marked.end.clamp(start, end),
                end,
            ];
            for pair in cuts.windows(2) {
                if pair[1] > pair[0] {
                    let inside = pair[0] >= marked.start && pair[1] <= marked.end;
                    split.push(TextRun {
                        len: pair[1] - pair[0],
                        underline: if inside {
                            Some(UnderlineStyle {
                                thickness: px(1.),
                                color: None,
                                wavy: false,
                            })
                        } else {
                            run.underline
                        },
                        ..run.clone()
                    });
                }
            }
            start = end;
        }
        runs = split;
    }
    runs
}

impl RichTextEditor {
    #[allow(clippy::too_many_lines)] // One arm per block kind, plus dividers.
    fn render_block(&self, ix: usize, window: &Window, cx: &Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let c = theme.colors;
        let block = &self.doc.blocks()[ix];
        let base = theme.metrics.font_size;
        let focused = self.focus_handle.is_focused(window);
        let range = self.selection.range();
        let head = self.selection.head;
        let in_selection = ix >= range.start.block && ix <= range.end.block;

        if block.kind == BlockKind::Divider {
            let rows = self.rows.clone();
            let selected = in_selection && !range.is_empty();
            let caret = focused && head.block == ix && range.is_empty() && !self.read_only;
            let highlight = c.primary.opacity(0.2);
            return div()
                .id(("rich-text-block", ix))
                .w_full()
                .h(px(18.))
                .flex()
                .items_center()
                .rounded(theme.radius(Radius::Sm))
                .when(selected || caret, |this| this.bg(highlight))
                .child(div().w_full().h(px(1.)).bg(c.border))
                .child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, (), _, _| {
                            if let Some(row) = rows.borrow_mut().get_mut(ix) {
                                *row = Some(RowLayout::Divider(bounds));
                            }
                        },
                    )
                    .absolute()
                    .inset_0(),
                )
                .relative()
                .into_any_element();
        }

        let (text_size, weight, color) = match block.kind {
            BlockKind::Heading(1) => (base * 1.6, FontWeight::BOLD, c.foreground),
            BlockKind::Heading(2) => (base * 1.35, FontWeight::SEMIBOLD, c.foreground),
            BlockKind::Heading(_) => (base * 1.15, FontWeight::SEMIBOLD, c.foreground),
            BlockKind::Quote | BlockKind::Todo { checked: true } => {
                (base, FontWeight::NORMAL, c.muted_foreground)
            }
            BlockKind::Code => (theme.metrics.font_size_sm, FontWeight::NORMAL, c.foreground),
            _ => (base, FontWeight::NORMAL, c.foreground),
        };
        let line_height = text_size * LINE_HEIGHT;
        let checked = block.kind == BlockKind::Todo { checked: true };
        let marked = self.marked.as_ref().and_then(|marked| {
            let start = self.doc.from_flat(marked.start);
            let end = self.doc.from_flat(marked.end);
            (start.block == ix).then(|| start.offset..end.offset.max(start.offset))
        });
        let text = SharedString::from(block.text.clone());
        let styled = if block.text.is_empty() {
            StyledText::new(text)
        } else if block.kind == BlockKind::Code {
            let mut kept = self.code_colors.borrow_mut();
            let colors = kept
                .remove(&ix)
                .filter(|colors| colors.is_of(&block.text))
                .unwrap_or_else(|| CodeColors::new(self.code_language, &block.text));
            let styled = StyledText::new(text).with_highlights(colors.styles(theme));
            kept.insert(ix, colors);
            styled
        } else {
            StyledText::new(text)
                .with_runs(text_runs(block, theme, weight, color, checked, marked, &c))
        };

        let selected = (in_selection && !range.is_empty()).then(|| {
            let part = self.doc.block_range(ix, &range);
            (part, ix < range.end.block)
        });
        let paint = BlockPaint {
            ix,
            layout: styled.layout().clone(),
            selected,
            caret: (head.block == ix && range.is_empty()).then_some(head.offset),
            show_caret: focused && self.cursor_visible && !self.read_only,
            autoscroll: self.autoscroll.clone(),
            scroll: self.scroll.clone(),
            rows: self.rows.clone(),
            selection_color: c.primary.opacity(0.2),
            caret_color: c.foreground,
        };
        let placeholder =
            (ix == 0 && self.doc.is_empty() && !self.placeholder.is_empty()).then(|| {
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .text_color(c.muted_foreground)
                    .child(self.placeholder.clone())
            });
        let text = div()
            .relative()
            .flex_1()
            .min_w_0()
            .text_size(text_size)
            .line_height(line_height)
            .text_color(color)
            .child(
                canvas(|_, _, _| {}, move |_, (), window, _| paint.paint(window))
                    .absolute()
                    .inset_0(),
            )
            .children(placeholder)
            .child(styled);

        let row = div().id(("rich-text-block", ix)).w_full().flex();
        let gutter = |content: AnyElement| {
            div()
                .flex_none()
                .w(INDENT)
                .h(line_height)
                .flex()
                .items_center()
                .text_size(text_size)
                .text_color(c.muted_foreground)
                .child(content)
        };
        let indent = INDENT * f32::from(block.indent);
        match block.kind {
            BlockKind::Bullet => {
                let bullet = ["•", "◦", "▪"][usize::from(block.indent) % 3];
                row.pl(indent)
                    .child(gutter(bullet.into_any_element()))
                    .child(text)
                    .into_any_element()
            }
            BlockKind::Numbered => {
                let number = format!("{}.", self.doc.list_number(ix));
                row.pl(indent)
                    .child(gutter(number.into_any_element()))
                    .child(text)
                    .into_any_element()
            }
            BlockKind::Todo { checked } => {
                let radius = theme.radius(Radius::Sm);
                let box_ = div()
                    .id(("rich-text-check", ix))
                    .size(px(14.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .border_1()
                    .rounded(radius)
                    .border_color(if checked { c.primary } else { c.input })
                    .when(checked, |this| {
                        this.bg(c.primary)
                            .text_color(c.primary_foreground)
                            .child(Icon::new(IconName::Check).size_px(px(12.)))
                    })
                    .when(!self.read_only, gpui::Styled::cursor_pointer)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            window.prevent_default();
                            this.toggle_checked_at(ix, cx);
                        }),
                    );
                row.pl(indent)
                    .child(gutter(box_.into_any_element()))
                    .child(text)
                    .into_any_element()
            }
            BlockKind::Quote => row
                .border_l_2()
                .border_color(c.border)
                .pl_3()
                .child(text)
                .into_any_element(),
            BlockKind::Code => row
                .font_mono(cx)
                .px_3()
                .py_2()
                .when(!self.bare, |this| {
                    this.bg(c.muted).rounded(theme.radius(Radius::Md))
                })
                .child(text)
                .into_any_element(),
            BlockKind::Heading(_) => row
                .when(ix > 0, gpui::Styled::pt_2)
                .child(text)
                .into_any_element(),
            BlockKind::Paragraph | BlockKind::Divider => row.child(text).into_any_element(),
        }
    }

    #[allow(clippy::too_many_lines)] // One control per format.
    fn render_toolbar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let kind = self.current_kind();
        let mark = |id: &'static str, icon: IconName, mark: Mark, tip: String| {
            Toggle::new(id)
                .icon(icon)
                .small()
                .pressed(self.mark_active(mark))
                .tooltip(tip)
                .on_change(cx.listener(move |this, _: &bool, window, cx| {
                    this.toggle_mark(mark, cx);
                    window.focus(&this.focus_handle, cx);
                }))
        };
        let block = |id: &'static str, icon: IconName, target: BlockKind, tip: String| {
            Toggle::new(id)
                .icon(icon)
                .small()
                .pressed(kind.same_kind(target))
                .tooltip(tip)
                .on_change(cx.listener(move |this, _: &bool, window, cx| {
                    this.toggle_block_kind(target, cx);
                    window.focus(&this.focus_handle, cx);
                }))
        };
        let in_link = self.doc.link_at(self.selection.head).is_some();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(c.border)
            .child(
                Select::new("rich-text-block-kind")
                    .small()
                    .width(px(140.))
                    .placeholder("List")
                    .items(
                        BLOCK_ITEMS
                            .iter()
                            .map(|(value, label)| SelectItem::new(*value, *label)),
                    )
                    .value(kind_value(kind))
                    .on_change(cx.listener(|this, value: &SharedString, window, cx| {
                        let kind = value_kind(value);
                        let blocks = this.selected_blocks();
                        this.edit(EditKind::Other, cx, |this| {
                            this.doc.set_kind(blocks, kind);
                            this.selection
                        });
                        window.focus(&this.focus_handle, cx);
                    })),
            )
            .child(div().h(px(20.)).child(Separator::vertical()))
            .child(mark(
                "rt-bold",
                IconName::Bold,
                Mark::Bold,
                keys("Bold ⌘B", "Bold Ctrl+B"),
            ))
            .child(mark(
                "rt-italic",
                IconName::Italic,
                Mark::Italic,
                keys("Italic ⌘I", "Italic Ctrl+I"),
            ))
            .child(mark(
                "rt-underline",
                IconName::Underline,
                Mark::Underline,
                keys("Underline ⌘U", "Underline Ctrl+U"),
            ))
            .child(mark(
                "rt-strike",
                IconName::Strikethrough,
                Mark::Strike,
                keys("Strikethrough ⇧⌘X", "Strikethrough Ctrl+Shift+X"),
            ))
            .child(mark(
                "rt-code",
                IconName::Code,
                Mark::Code,
                keys("Inline code ⌘E", "Inline code Ctrl+E"),
            ))
            .child(
                Toggle::new("rt-link")
                    .icon(IconName::Link)
                    .small()
                    .pressed(in_link || self.link_editor.is_some())
                    .tooltip(keys("Link ⌘K", "Link Ctrl+K"))
                    .on_change(cx.listener(|this, _: &bool, window, cx| {
                        this.edit_link(&EditLink, window, cx);
                    })),
            )
            .child(div().h(px(20.)).child(Separator::vertical()))
            .child(block(
                "rt-bullet",
                IconName::List,
                BlockKind::Bullet,
                keys("Bulleted list ⇧⌘8", "Bulleted list Ctrl+Shift+8"),
            ))
            .child(block(
                "rt-numbered",
                IconName::ListOrdered,
                BlockKind::Numbered,
                keys("Numbered list ⇧⌘7", "Numbered list Ctrl+Shift+7"),
            ))
            .child(block(
                "rt-todo",
                IconName::ListChecks,
                BlockKind::Todo { checked: false },
                keys("Checklist ⇧⌘9", "Checklist Ctrl+Shift+9"),
            ))
            .child(
                Button::new("rt-divider")
                    .icon(IconName::Minus)
                    .ghost()
                    .small()
                    .tooltip("Divider")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_block_kind(BlockKind::Divider, cx);
                        window.focus(&this.focus_handle, cx);
                    })),
            )
            .child(div().h(px(20.)).child(Separator::vertical()))
            .child(
                Button::new("rt-undo")
                    .icon(IconName::Undo)
                    .ghost()
                    .small()
                    .tooltip(keys("Undo ⌘Z", "Undo Ctrl+Z"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.undo(&super::Undo, window, cx);
                        window.focus(&this.focus_handle, cx);
                    })),
            )
            .child(
                Button::new("rt-redo")
                    .icon(IconName::Redo)
                    .ghost()
                    .small()
                    .tooltip(keys("Redo ⇧⌘Z", "Redo Ctrl+Shift+Z"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.redo(&super::Redo, window, cx);
                        window.focus(&this.focus_handle, cx);
                    })),
            )
    }

    fn render_link_bar(&self, link: &LinkEditor, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        let existing = self.doc.link_at(link.range.start).is_some();
        div()
            .key_context(LINK_CONTEXT)
            .on_action(cx.listener(|this, _: &CloseLink, window, cx| {
                this.close_link(window, cx);
            }))
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .border_b_1()
            .border_color(c.border)
            .child(Icon::new(IconName::Link).color(c.muted_foreground))
            .child(div().flex_1().child(link.input.clone()))
            .child(
                Button::new("rt-link-apply")
                    .label("Apply")
                    .small()
                    .on_click(cx.listener(|this, _, window, cx| {
                        let url = this
                            .link_editor
                            .as_ref()
                            .map_or_default(|link| link.input.read(cx).text().clone());
                        this.apply_link(&url, window, cx);
                    })),
            )
            .when(existing, |this| {
                this.child(
                    Button::new("rt-link-remove")
                        .label("Remove")
                        .ghost()
                        .small()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.apply_link("", window, cx);
                        })),
                )
            })
    }

    pub(super) fn edit_link(&mut self, _: &EditLink, window: &mut Window, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        let mut range = self.selection.range();
        let current = self.doc.link_at(range.start);
        if range.is_empty() {
            match &current {
                Some((_, link_range)) => range = link_range.clone(),
                None => return,
            }
        }
        if range.start.block != range.end.block
            && self.doc.blocks()[range.start.block].kind.is_plain()
        {
            return;
        }
        let url = current.map_or_default(|(url, _)| url);
        let input = cx.new(|cx| {
            let mut input = TextInput::new(window, cx).placeholder("https://…").small();
            input.set_text(url, cx);
            input
        });
        let subscription = cx.subscribe_in(&input, window, |this, _, event, window, cx| {
            if let InputEvent::Submit(url) = event {
                let url = url.clone();
                this.apply_link(&url, window, cx);
            }
        });
        window.focus(&input.focus_handle(cx), cx);
        self.selection = Selection {
            anchor: range.start,
            head: range.end,
        };
        self.link_editor = Some(LinkEditor {
            input,
            range,
            _subscription: subscription,
        });
        cx.notify();
    }

    /**
     * Sets the edited range's link (removes it for an empty URL) and
     * closes the link bar.
     */
    pub fn apply_link(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(link) = self.link_editor.take() else {
            return;
        };
        let url = url.trim();
        let target = (!url.is_empty()).then(|| SharedString::from(url.to_string()));
        let range = link.range;
        self.edit(EditKind::Other, cx, |this| {
            this.doc.set_link(&range, target);
            Selection {
                anchor: range.start,
                head: range.end,
            }
        });
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn close_link(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.link_editor = None;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    /// The document position under a window point, from the last paint.
    pub(super) fn pos_for_point(&self, at: Point<Pixels>) -> Option<Pos> {
        let rows = self.rows.borrow();
        let bounds_of = |row: &RowLayout| match row {
            RowLayout::Text(layout) => layout.bounds(),
            RowLayout::Divider(bounds) => *bounds,
        };
        let (ix, row) = rows
            .iter()
            .enumerate()
            .filter_map(|(ix, row)| row.as_ref().map(|row| (ix, row)))
            .min_by_key(|(_, row)| {
                let bounds = bounds_of(row);
                let distance = if at.y < bounds.top() {
                    bounds.top() - at.y
                } else if at.y > bounds.bottom() {
                    at.y - bounds.bottom()
                } else {
                    Pixels::ZERO
                };
                // Integer key: whole pixels are precise enough here.
                (f32::from(distance) * 4.) as i64
            })?;
        let pos = match row {
            RowLayout::Divider(_) => Pos::new(ix, 0),
            RowLayout::Text(layout) => {
                let bounds = layout.bounds();
                let half = layout.line_height() / 2.;
                let y = at.y.clamp(
                    bounds.top() + px(1.),
                    (bounds.bottom() - px(1.)).max(bounds.top() + half),
                );
                let offset = layout
                    .index_for_position(point(at.x, y))
                    .unwrap_or_else(|ix| ix);
                Pos::new(ix, offset)
            }
        };
        Some(self.doc.clamp(pos))
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.link_editor.is_some() {
            self.link_editor = None;
        }
        window.focus(&self.focus_handle, cx);
        let Some(pos) = self.pos_for_point(event.position) else {
            return;
        };
        if (event.modifiers.secondary(cx) || self.read_only)
            && let Some((url, _)) = self.doc.link_at(pos)
        {
            cx.emit(RichTextEvent::LinkClicked(url));
            return;
        }
        self.selection = match event.click_count {
            2 => self.word_selection(pos),
            n if n >= 3 => self.block_selection(pos),
            _ if event.modifiers.shift => Selection {
                anchor: self.selection.anchor,
                head: pos,
            },
            _ => Selection::caret(pos),
        };
        self.selecting = true;
        self.goal_x = None;
        self.after_move(cx);
    }

    fn on_mouse_move(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selecting || event.pressed_button != Some(MouseButton::Left) {
            return;
        }
        if let Some(pos) = self.pos_for_point(event.position)
            && pos != self.selection.head
        {
            self.selection.head = pos;
            self.after_move(cx);
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecting = false;
    }
}

impl Render for RichTextEditor {
    #[allow(clippy::too_many_lines)] // Mostly the action handlers.
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let c = theme.colors;
        let count = self.doc.blocks().len();
        {
            let mut rows = self.rows.borrow_mut();
            rows.clear();
            rows.resize(count, None);
        }
        let blocks: Vec<AnyElement> = (0..count)
            .map(|ix| self.render_block(ix, window, cx))
            .collect();
        let entity = cx.entity();
        let focus_handle = self.focus_handle.clone();

        let content = div()
            .id("rich-text-content")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .contain_scroll(&self.scroll)
            .when_some(self.height, gpui::Styled::h)
            .when_some(self.max_height, gpui::Styled::max_h)
            .when(!self.bare, |this| this.px_4().py_3())
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, cx| {
                        window.handle_input(
                            &focus_handle,
                            ElementInputHandler::new(bounds, entity),
                            cx,
                        );
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(div().flex().flex_col().gap_1().children(blocks));

        let toolbar = if self.toolbar && !self.read_only {
            Some(self.render_toolbar(cx).into_any_element())
        } else {
            None
        };
        let link_bar = self
            .link_editor
            .as_ref()
            .map(|link| self.render_link_bar(link, cx).into_any_element());

        div()
            .id("rich-text")
            .key_context(KEY_CONTEXT)
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::delete_word_left))
            .on_action(cx.listener(Self::delete_word_right))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::word_left))
            .on_action(cx.listener(Self::word_right))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_word_left))
            .on_action(cx.listener(Self::select_word_right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::select_to_home))
            .on_action(cx.listener(Self::select_to_end))
            .on_action(cx.listener(Self::doc_start))
            .on_action(cx.listener(Self::doc_end))
            .on_action(cx.listener(Self::select_to_doc_start))
            .on_action(cx.listener(Self::select_to_doc_end))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::enter))
            .on_action(cx.listener(Self::line_break))
            .on_action(cx.listener(Self::indent))
            .on_action(cx.listener(Self::outdent))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::undo))
            .on_action(cx.listener(Self::redo))
            .on_action(cx.listener(Self::toggle_bold))
            .on_action(cx.listener(Self::toggle_italic))
            .on_action(cx.listener(Self::toggle_underline))
            .on_action(cx.listener(Self::toggle_strike))
            .on_action(cx.listener(Self::toggle_code))
            .on_action(cx.listener(Self::edit_link))
            .on_action(cx.listener(Self::paragraph))
            .on_action(cx.listener(Self::heading1))
            .on_action(cx.listener(Self::heading2))
            .on_action(cx.listener(Self::heading3))
            .on_action(cx.listener(Self::bullet_list))
            .on_action(cx.listener(Self::numbered_list))
            .on_action(cx.listener(Self::todo_list))
            .on_action(cx.listener(Self::quote))
            .on_action(cx.listener(Self::code_block))
            .on_action(cx.listener(Self::toggle_checked))
            .on_action(cx.listener(Self::show_character_palette))
            .flex()
            .flex_col()
            .w_full()
            .when(!self.bare, |this| {
                this.bg(c.background)
                    .border_1()
                    .border_color(c.border)
                    .radius(Radius::Lg, cx)
                    .focus_ring(cx)
            })
            .overflow_hidden()
            .children(toolbar)
            .children(link_bar)
            .child(content)
    }
}

impl EntityInputHandler for RichTextEditor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let text = self.doc.plain_text();
        let range = range_from_utf16(&text, &range_utf16);
        let range = range.start.min(text.len())..range.end.min(text.len());
        actual_range.replace(range_to_utf16(&text, &range));
        Some(text[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let text = self.doc.plain_text();
        let range = self.selection.range();
        let flat = self.doc.to_flat(range.start)..self.doc.to_flat(range.end);
        Some(UTF16Selection {
            range: range_to_utf16(&text, &flat),
            reversed: self.selection.head < self.selection.anchor,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let marked = self.marked.as_ref()?;
        Some(range_to_utf16(&self.doc.plain_text(), marked))
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        self.select_input_range(range_utf16);
        self.marked = None;
        self.type_text(new_text, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.read_only {
            return;
        }
        self.select_input_range(range_utf16);
        let start = self.doc.to_flat(self.selection.range().start);
        self.replace_selection(new_text, EditKind::Typing, cx);
        if new_text.is_empty() {
            self.marked = None;
        } else {
            self.marked = Some(start..start + new_text.len());
            if let Some(selected) = new_selected_range_utf16 {
                let inner = range_from_utf16(new_text, &selected);
                self.selection = Selection {
                    anchor: self.doc.from_flat(start + inner.start),
                    head: self.doc.from_flat(start + inner.end),
                };
            }
        }
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        _: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let text = self.doc.plain_text();
        let range = range_from_utf16(&text, &range_utf16);
        let pos = self.doc.from_flat(range.start);
        let Some(RowLayout::Text(layout)) = self.row(pos.block) else {
            return None;
        };
        let at = layout.position_for_index(pos.offset)?;
        Some(Bounds::new(at, size(px(1.), layout.line_height())))
    }

    fn character_index_for_point(
        &mut self,
        point: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let pos = self.pos_for_point(point)?;
        let text = self.doc.plain_text();
        let flat = self.doc.to_flat(pos);
        Some(range_to_utf16(&text, &(flat..flat)).start)
    }
}

impl RichTextEditor {
    fn select_input_range(&mut self, range_utf16: Option<Range<usize>>) {
        let flat = range_utf16
            .map(|range| range_from_utf16(&self.doc.plain_text(), &range))
            .or_else(|| self.marked.clone());
        if let Some(flat) = flat {
            self.selection = Selection {
                anchor: self.doc.from_flat(flat.start),
                head: self.doc.from_flat(flat.end),
            };
        }
    }
}
