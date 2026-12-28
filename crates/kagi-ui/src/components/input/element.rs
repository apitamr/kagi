//! The element that shapes, scrolls and paints the input's text.

use gpui::{
    App, Bounds, ContentMask, ElementId, ElementInputHandler, Entity, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, PaintQuad, Pixels, Point, SharedString, Style,
    TextAlign, TextRun, UnderlineStyle, Window, fill, point, prelude::*, px, relative, size,
};
use smallvec::SmallVec;

use super::{
    TextInput,
    layout::{MASK_CHAR, TextLayout},
    text,
};
use crate::theme::ActiveTheme;

pub struct TextElement {
    input: Entity<TextInput>,
}

impl TextElement {
    pub fn new(input: Entity<TextInput>) -> Self {
        Self { input }
    }
}

pub struct PrepaintState {
    layout: Option<TextLayout>,
    scroll: Point<Pixels>,
    cursor: Option<PaintQuad>,
    selection: SmallVec<[PaintQuad; 3]>,
}

impl IntoElement for TextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

const CURSOR_WIDTH: Pixels = px(1.);

/// Rows other than the last extend to the right edge (`width`).
fn selection_quads(
    layout: &TextLayout,
    start: usize,
    end: usize,
    width: Pixels,
    origin: Point<Pixels>,
    color: gpui::Hsla,
) -> SmallVec<[PaintQuad; 3]> {
    let line_height = layout.line_height();
    let a = layout.position_for_offset(start);
    let b = layout.position_for_offset(end);
    let row = |top: Pixels, left: Pixels, right: Pixels| {
        fill(
            Bounds::from_corners(
                origin + point(left, top),
                origin + point(right, top + line_height),
            ),
            color,
        )
    };
    let mut quads = SmallVec::new();
    if a.y == b.y {
        quads.push(row(a.y, a.x, b.x));
    } else {
        quads.push(row(a.y, a.x, width.max(a.x)));
        if b.y - a.y > line_height {
            quads.push(fill(
                Bounds::from_corners(
                    origin + point(Pixels::ZERO, a.y + line_height),
                    origin + point(width, b.y),
                ),
                color,
            ));
        }
        quads.push(row(b.y, Pixels::ZERO, b.x));
    }
    quads
}

fn scroll_into_view(
    mut scroll: Point<Pixels>,
    caret: Point<Pixels>,
    layout: &TextLayout,
    bounds: Bounds<Pixels>,
    multi_line: bool,
    follow_caret: bool,
) -> Point<Pixels> {
    let line_height = layout.line_height();
    if multi_line {
        let height = bounds.size.height;
        if follow_caret {
            if caret.y + line_height - scroll.y > height {
                scroll.y = caret.y + line_height - height;
            } else if caret.y < scroll.y {
                scroll.y = caret.y;
            }
        }
        scroll.y = scroll
            .y
            .min((layout.height() - height).max(Pixels::ZERO))
            .max(Pixels::ZERO);
        scroll.x = Pixels::ZERO;
    } else {
        let width = bounds.size.width - CURSOR_WIDTH;
        if caret.x - scroll.x > width {
            scroll.x = caret.x - width;
        } else if caret.x < scroll.x {
            scroll.x = caret.x;
        }
        scroll.x = scroll.x.min((layout.width() - width).max(Pixels::ZERO));
        scroll.y = Pixels::ZERO;
    }
    scroll
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();
        style.size.height = if self.input.read(cx).is_multi_line() {
            relative(1.).into()
        } else {
            window.line_height().into()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let colors = cx.theme().colors;
        let input = self.input.read(cx);
        let multi_line = input.is_multi_line();
        let style = window.text_style();
        let line_height = window.line_height();
        let empty = input.content.is_empty();

        let mask_stops =
            (input.is_masked() && !empty).then(|| text::grapheme_stops(&input.content));
        let (display_text, color): (SharedString, _) = if empty {
            match &input.stand_in {
                Some(stand_in) => (stand_in.clone(), style.color),
                None => (input.placeholder.clone(), colors.muted_foreground),
            }
        } else if let Some(stops) = &mask_stops {
            let mask: String = std::iter::repeat_n(MASK_CHAR, stops.len() - 1).collect();
            (mask.into(), style.color)
        } else {
            (input.content.clone(), style.color)
        };

        let run = TextRun {
            len: display_text.len(),
            font: style.font(),
            color,
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let runs = match input.marked_range.as_ref() {
            Some(marked) if !empty && mask_stops.is_none() => [
                TextRun {
                    len: marked.start,
                    ..run.clone()
                },
                TextRun {
                    len: marked.end - marked.start,
                    underline: Some(UnderlineStyle {
                        color: Some(color),
                        thickness: px(1.),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - marked.end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|run| run.len > 0)
            .collect(),
            _ => vec![run],
        };

        let font_size = style.font_size.to_pixels(window.rem_size());
        let wrap_width = multi_line.then_some(bounds.size.width - CURSOR_WIDTH);
        let lines = window
            .text_system()
            .shape_text(display_text, font_size, &runs, wrap_width, None)
            .unwrap_or_default();
        let layout = TextLayout::new(lines, line_height, mask_stops);

        let cursor_pos = if empty {
            Point::default()
        } else {
            layout.position_for_offset(input.cursor_offset())
        };

        let scroll = scroll_into_view(
            input.scroll,
            cursor_pos,
            &layout,
            bounds,
            multi_line,
            input.autoscroll,
        );

        let origin = bounds.origin - scroll;
        let (selection, cursor) = if input.selected_range.is_empty() || empty {
            let cursor = fill(
                Bounds::new(origin + cursor_pos, size(CURSOR_WIDTH, line_height)),
                colors.foreground,
            );
            (SmallVec::new(), Some(cursor))
        } else {
            let selection = selection_quads(
                &layout,
                input.selected_range.start,
                input.selected_range.end,
                bounds.size.width,
                origin,
                colors.primary.opacity(0.2),
            );
            (selection, None)
        };

        PrepaintState {
            layout: Some(layout),
            scroll,
            cursor,
            selection,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let input = self.input.read(cx);
        let focus_handle = input.focus_handle.clone();
        let show_cursor =
            input.cursor_visible && !input.read_only && focus_handle.is_focused(window);

        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );

        let Some(layout) = prepaint.layout.take() else {
            return;
        };
        let origin = bounds.origin - prepaint.scroll;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for selection in prepaint.selection.drain(..) {
                window.paint_quad(selection);
            }
            let line_height = layout.line_height();
            for (top, line) in layout.lines() {
                let line_origin = origin + point(Pixels::ZERO, top);
                let line_bottom = line_origin.y + line.size(line_height).height;
                if line_bottom < bounds.top() || line_origin.y > bounds.bottom() {
                    continue;
                }
                // Painting only fails if glyph rasterization fails; nothing to recover.
                line.paint(line_origin, line_height, TextAlign::Left, None, window, cx)
                    .ok();
            }
            if show_cursor && let Some(cursor) = prepaint.cursor.take() {
                window.paint_quad(cursor);
            }
        });

        let scroll = prepaint.scroll;
        self.input.update(cx, |input, _| {
            input.last_layout = Some(layout);
            input.last_bounds = Some(bounds);
            input.scroll = scroll;
            input.autoscroll = false;
        });
    }
}
