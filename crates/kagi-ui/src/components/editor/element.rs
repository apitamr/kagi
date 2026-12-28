/*!
 * The element that lays out, highlights and paints the editor's visible display lines (see [`super::display`]).
 * Only the lines on screen are shaped; without soft wrap, long lines scroll horizontally.
 */

use std::ops::Range;

use gpui::{
    App, Bounds, ContentMask, ElementId, ElementInputHandler, Entity, Font, FontStyle,
    GlobalElementId, Hsla, InspectorElementId, IntoElement, LayoutId, PaintQuad, Pixels, Point,
    ShapedLine, Style, TextAlign, TextRun, TransformationMatrix, UnderlineStyle, Window, fill,
    outline, point, prelude::*, px, relative, size,
};

use super::{
    Autoscroll, CursorShape, Editor, SCROLL_OFF,
    buffer::expand_tabs,
    display::DisplayMap,
    doc::Doc,
    language::Highlight,
    text::{closing, opening},
    vim::{Align, VisualShape},
};
use crate::{
    icon::IconName,
    theme::{ActiveTheme, SyntaxColors},
};

pub struct EditorElement {
    editor: Entity<Editor>,
}

impl EditorElement {
    pub fn new(editor: Entity<Editor>) -> Self {
        Self { editor }
    }
}

impl IntoElement for EditorElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

struct Line {
    ix: usize,
    row: usize,
    row_start: usize,
    start: usize,
    end: usize,
    first: bool,
    last: bool,
    fold_end: Option<usize>,
    shaped: ShapedLine,
    /// For rows with tabs: the row-relative source byte of each display byte.
    map: Option<Vec<usize>>,
    display_start: usize,
}

impl Line {
    fn row_display(&self, offset: usize) -> usize {
        let local = offset - self.row_start;
        match &self.map {
            None => local,
            Some(map) => map.partition_point(|&source| source < local),
        }
    }

    fn x_for(&self, offset: usize) -> Pixels {
        let offset = offset.clamp(self.start, self.end);
        self.shaped
            .x_for_index(self.row_display(offset) - self.display_start)
    }

    fn offset_at_x(&self, x: Pixels) -> usize {
        let display = self.display_start + self.shaped.closest_index_for_x(x);
        let local = match &self.map {
            None => display,
            Some(map) => map[display.min(map.len() - 1)],
        };
        let offset = self.row_start + local;
        // The end of a non-last segment is the next one's start.
        if !self.last && offset >= self.end && self.end > self.start {
            self.end - 1
        } else {
            offset.clamp(self.start, self.end)
        }
    }
}

/// What the last paint laid out, kept for hit-testing and IME.
pub struct EditorLayout {
    pub text_bounds: Bounds<Pixels>,
    line_height: Pixels,
    char_width: Pixels,
    lines: Vec<Line>,
    /// The scrollbar's track, when the text is taller than the view.
    pub scrollbar: Option<Bounds<Pixels>>,
    /// Scroll range the track maps to (from 0).
    pub max_scroll: Pixels,
}

/// Width of the scrollbar track.
pub const SCROLLBAR_WIDTH: Pixels = px(10.);

impl EditorLayout {
    /// Advance of one monospace char.
    pub fn char_width(&self) -> Pixels {
        self.char_width
    }

    /// The scroll position for a pointer at `y` on the track (the thumb centered on the pointer).
    pub fn scroll_for_track_y(&self, y: Pixels) -> Option<Pixels> {
        let track = self.scrollbar?;
        let ratio = ((y - track.top()) / track.size.height).clamp(0., 1.);
        Some(self.max_scroll * ratio)
    }
}

impl EditorLayout {
    fn line(&self, ix: usize) -> Option<&Line> {
        let first = self.lines.first()?.ix;
        self.lines.get(ix.checked_sub(first)?)
    }

    fn line_ix_at(&self, map: &DisplayMap, y: Pixels, scroll: Point<Pixels>) -> usize {
        let y = y - self.text_bounds.top() + scroll.y;
        ((y / self.line_height).floor().max(0.) as usize).min(map.lines.len().saturating_sub(1))
    }

    pub fn offset_for_position(
        &self,
        doc: &Doc,
        map: &DisplayMap,
        position: Point<Pixels>,
        scroll: Point<Pixels>,
    ) -> usize {
        if map.lines.is_empty() {
            return 0;
        }
        let ix = self.line_ix_at(map, position.y, scroll);
        let x = (position.x - self.text_bounds.left() + scroll.x).max(Pixels::ZERO);
        if let Some(line) = self.line(ix) {
            return line.offset_at_x(x);
        }
        map.offset_at(doc, ix, (x / self.char_width).round() as usize)
    }

    /// The row whose gutter is under `position`, if it's over the gutter.
    pub fn gutter_row_at(
        &self,
        map: &DisplayMap,
        position: Point<Pixels>,
        scroll: Point<Pixels>,
    ) -> Option<usize> {
        if position.x >= self.text_bounds.left() || map.lines.is_empty() {
            return None;
        }
        let ix = self.line_ix_at(map, position.y, scroll);
        map.lines.get(ix).map(|line| line.row)
    }

    pub fn bounds_for_offset(
        &self,
        doc: &Doc,
        map: &DisplayMap,
        offset: usize,
        scroll: Point<Pixels>,
    ) -> Option<Bounds<Pixels>> {
        let line = self.line(map.line_of(doc, offset))?;
        let origin = point(
            self.text_bounds.left() + line.x_for(offset) - scroll.x,
            self.text_bounds.top() + self.line_height * line.ix as f32 - scroll.y,
        );
        Some(Bounds::new(origin, size(self.char_width, self.line_height)))
    }
}

pub struct Prepared {
    layout: Option<EditorLayout>,
    scroll: Point<Pixels>,
    /// Painted under the text: current line, selections, matches.
    backgrounds: Vec<PaintQuad>,
    gutter: Vec<(Point<Pixels>, ShapedLine)>,
    /// Fold chevrons: where, which, what color.
    fold_icons: Vec<(Bounds<Pixels>, IconName, Hsla)>,
    chips: Vec<(Point<Pixels>, ShapedLine)>,
    /// Wavy diagnostic underlines: origin, width, color.
    squiggles: Vec<(Point<Pixels>, Pixels, Hsla)>,
    /// Painted over the text: cursors and IME underline.
    overlays: Vec<PaintQuad>,
    /// Chars under block cursors, redrawn in the background color.
    cursor_glyphs: Vec<(Point<Pixels>, ShapedLine)>,
    /// Painted last, over the text: the scrollbar thumb and ticks.
    scrollbar: Vec<PaintQuad>,
}

fn run(len: usize, font: &Font, color: Hsla) -> TextRun {
    TextRun {
        len,
        font: font.clone(),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

pub(super) fn highlight_style(
    highlight: Highlight,
    syntax: &SyntaxColors,
    muted: Hsla,
) -> (Hsla, bool) {
    match highlight {
        Highlight::Comment => (syntax.comment, true),
        Highlight::Keyword => (syntax.keyword, false),
        Highlight::String => (syntax.string, false),
        Highlight::Escape => (syntax.escape, false),
        Highlight::Number => (syntax.number, false),
        Highlight::Constant => (syntax.constant, false),
        Highlight::Function => (syntax.function, false),
        Highlight::Type => (syntax.type_name, false),
        Highlight::Property => (syntax.property, false),
        Highlight::Operator => (syntax.operator, false),
        Highlight::Punctuation => (syntax.punctuation, false),
        Highlight::Attribute => (syntax.attribute, false),
        Highlight::Tag => (syntax.tag, false),
        Highlight::Dimmed => (muted, false),
    }
}

/// The bracket matching one at (or just before) `offset`, searched within a bounded distance.
fn matching_bracket(text: &str, offset: usize) -> Option<(usize, usize)> {
    const LIMIT: usize = 20_000;
    let at_bracket = |ix: usize| {
        text[ix..]
            .chars()
            .next()
            .filter(|&c| "()[]{}".contains(c))
            .map(|c| (ix, c))
    };
    let (at, c) = at_bracket(offset).or_else(|| {
        let prev = text[..offset].chars().next_back()?;
        at_bracket(offset - prev.len_utf8())
    })?;
    let mut depth = 0usize;
    if let Some(close) = closing(c) {
        for (ix, ch) in text[at + 1..].char_indices().take(LIMIT) {
            if ch == c {
                depth += 1;
            } else if ch == close {
                if depth == 0 {
                    return Some((at, at + 1 + ix));
                }
                depth -= 1;
            }
        }
    } else {
        let open = opening(c)?;
        for (ix, ch) in text[..at].char_indices().rev().take(LIMIT) {
            if ch == c {
                depth += 1;
            } else if ch == open {
                if depth == 0 {
                    return Some((ix, at));
                }
                depth -= 1;
            }
        }
    }
    None
}

struct Geometry {
    text_left: Pixels,
    top: Pixels,
    line_height: Pixels,
    scroll: Point<Pixels>,
}

impl Geometry {
    fn line_top(&self, ix: usize) -> Pixels {
        self.top + self.line_height * ix as f32 - self.scroll.y
    }

    fn x(&self, x: Pixels) -> Pixels {
        self.text_left - self.scroll.x + x
    }

    fn rect(&self, ix: usize, x1: Pixels, x2: Pixels) -> Bounds<Pixels> {
        let top = self.line_top(ix);
        Bounds::from_corners(
            point(self.x(x1), top),
            point(self.x(x2), top + self.line_height),
        )
    }
}

/// The part of each visible line `range` covers, as `(line, x1, x2)`; past a row's end it covers a sliver for the newline.
fn range_spans<'a>(
    lines: &'a [Line],
    range: &'a Range<usize>,
    char_width: Pixels,
) -> impl Iterator<Item = (&'a Line, Pixels, Pixels)> + 'a {
    lines.iter().filter_map(move |line| {
        if range.end < line.start
            || range.start > line.end
            || (range.end == line.start && !range.is_empty())
            || (range.start == line.end && !line.last)
        {
            return None;
        }
        let x1 = line.x_for(range.start.max(line.start));
        let mut x2 = line.x_for(range.end.min(line.end));
        if line.last && range.end > line.end {
            x2 += char_width / 2.;
        }
        Some((line, x1, x2))
    })
}

impl Editor {
    /// Scrolls as asked, shapes the visible lines and computes everything to paint.
    #[allow(clippy::too_many_lines)] // One pass over the visible lines.
    fn prepare(
        &mut self,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> Prepared {
        let theme = cx.theme();
        let (c, syntax) = (theme.colors, theme.syntax);
        let style = window.text_style();
        let font = style.font();
        let italic = Font {
            style: FontStyle::Italic,
            ..font.clone()
        };
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = self.line_height();
        let text_system = window.text_system().clone();
        let shape = |text: String, runs: &[TextRun]| {
            text_system.shape_line(text.into(), font_size, runs, None)
        };
        let char_width = shape("m".into(), &[run(1, &font, c.foreground)]).width();

        let line_count = self.doc.buffer.line_count();
        let tab = self.doc.tab_size;
        // Numbers, then a three-column fold chevron.
        let gutter_cols = if self.line_numbers {
            line_count.to_string().len().max(3) + 4
        } else {
            3
        };
        let gutter_width = char_width * gutter_cols as f32;
        let text_bounds = Bounds::new(
            point(bounds.left() + gutter_width, bounds.top()),
            size(
                (bounds.size.width - gutter_width).max(Pixels::ZERO),
                bounds.size.height,
            ),
        );
        let wrap = self.soft_wrap.then(|| {
            (((text_bounds.size.width - char_width) / char_width).floor() as usize).max(8)
        });
        self.wrap_cols = wrap;
        if !self.display.is_current(&self.doc, wrap) {
            self.display = DisplayMap::build(&self.doc, wrap);
        }
        let total = self.display.lines.len();

        let head = self.doc.head();
        let cursor_line = self.display.line_of(&self.doc, head);
        let fit = ((bounds.size.height / line_height).floor() as usize).max(1);
        let cursor_top = line_height * cursor_line as f32;
        match self.autoscroll.take() {
            Some(Autoscroll::Fit) => {
                let off = SCROLL_OFF.min(fit.saturating_sub(1) / 2);
                let top_needed = line_height * cursor_line.saturating_sub(off) as f32;
                let bottom_needed = line_height * (cursor_line + off + 1).min(total) as f32;
                if top_needed < self.scroll.y {
                    self.scroll.y = top_needed;
                } else if bottom_needed > self.scroll.y + bounds.size.height {
                    self.scroll.y = bottom_needed - bounds.size.height;
                }
                if wrap.is_none() {
                    let col = self.display.col_in_line(&self.doc, cursor_line, head);
                    let x = char_width * col as f32;
                    let margin = char_width * 4.;
                    let width = text_bounds.size.width;
                    if x < self.scroll.x + margin {
                        self.scroll.x = (x - margin).max(Pixels::ZERO);
                    } else if x + char_width + margin > self.scroll.x + width {
                        self.scroll.x = x + char_width + margin - width;
                    }
                }
            }
            Some(Autoscroll::Align(align)) => {
                let slack = bounds.size.height - line_height;
                self.scroll.y = match align {
                    Align::Top => cursor_top,
                    Align::Center => cursor_top - slack / 2.,
                    Align::Bottom => cursor_top - slack,
                };
            }
            None => {}
        }
        /*
         * Past the end (up to the last line at the top), but only once the
         * text doesn't fit: a short document doesn't scroll at all.
         */
        let content = line_height * total as f32;
        self.max_scroll_y = if content > text_bounds.size.height {
            line_height * total.saturating_sub(1) as f32
        } else {
            Pixels::ZERO
        };
        self.scroll.y = self.scroll.y.clamp(Pixels::ZERO, self.max_scroll_y);
        /*
         * Never further right than the widest line (with the caret's
         * margin) needs: text that got narrower, by an edit or a
         * reformat, comes back into view.
         */
        self.scroll.x = if wrap.is_some() {
            Pixels::ZERO
        } else {
            let widest = char_width * (self.display.widest() + 5) as f32;
            let max_x = (widest - text_bounds.size.width).max(Pixels::ZERO);
            self.scroll.x.clamp(Pixels::ZERO, max_x)
        };
        let scroll = self.scroll;
        let geometry = Geometry {
            text_left: text_bounds.left(),
            top: text_bounds.top(),
            line_height,
            scroll,
        };

        let first = ((scroll.y / line_height).floor() as usize).min(total.saturating_sub(1));
        let end = (first + fit + 2).min(total);
        let visible = self.display.lines[first].start..self.display.lines[end - 1].end;
        let text = self.doc.buffer.text();
        let spans = self.doc.syntax.highlights(text, visible.clone());
        let spans = super::syntax::overlay(spans, self.doc.highlights_in(visible.clone()));
        let visible_rows = self.display.lines[first].row..self.display.lines[end - 1].row + 1;
        let foldable = self.doc.foldable_starts_in(visible_rows);
        self.spawn_parse_job(cx);
        let search_regex = self.search_highlight();
        let current_match = self.current_find_range();
        let buffer = &self.doc.buffer;
        let text = buffer.text();

        let mut lines: Vec<Line> = Vec::with_capacity(end - first);
        let mut row_cache: Option<(usize, String, Option<Vec<usize>>)> = None;
        let mut span_ix = 0;
        for (ix, info) in self.display.lines[first..end].iter().enumerate() {
            let row_start = buffer.line_start(info.row);
            if row_cache
                .as_ref()
                .is_none_or(|(row, _, _)| *row != info.row)
            {
                let source = buffer.line(info.row);
                row_cache = Some(match expand_tabs(source, tab) {
                    Some((display, map)) => (info.row, display, Some(map)),
                    None => (info.row, source.to_owned(), None),
                });
            }
            let Some((_, row_display, map)) = &row_cache else {
                continue;
            };
            let to_display = |offset: usize| {
                let local = offset - row_start;
                match map {
                    None => local,
                    Some(map) => map.partition_point(|&s| s < local),
                }
            };
            let (seg_start, seg_end) = (to_display(info.start), to_display(info.end));
            let display = row_display[seg_start..seg_end].to_owned();
            let mut runs = Vec::new();
            let mut pos = 0;
            while span_ix < spans.len() && spans[span_ix].range.end <= info.start {
                span_ix += 1;
            }
            for span in spans[span_ix..]
                .iter()
                .take_while(|s| s.range.start < info.end)
            {
                let from = to_display(span.range.start.max(info.start)) - seg_start;
                let to = to_display(span.range.end.min(info.end)) - seg_start;
                if from > pos {
                    runs.push(run(from - pos, &font, c.foreground));
                }
                if to > from.max(pos) {
                    let (color, is_italic) =
                        highlight_style(span.highlight, &syntax, c.muted_foreground);
                    let face = if is_italic { &italic } else { &font };
                    runs.push(run(to - from.max(pos), face, color));
                    pos = to;
                }
                pos = pos.max(from);
            }
            if display.len() > pos {
                runs.push(run(display.len() - pos, &font, c.foreground));
            }
            let shaped = shape(display, &runs);
            lines.push(Line {
                ix: first + ix,
                row: info.row,
                row_start,
                start: info.start,
                end: info.end,
                first: info.first,
                last: info.last,
                fold_end: info.fold_end,
                shaped,
                map: map.clone(),
                display_start: seg_start,
            });
        }
        let line_at = |ix: usize| lines.get(ix.checked_sub(first)?);

        let mut backgrounds = Vec::new();
        let vim_shape = self
            .vim
            .as_ref()
            .and_then(|vim| vim.visual_shape(&self.doc));
        let selections: Vec<Range<usize>> = match &vim_shape {
            Some(VisualShape::Range(_)) => self
                .vim
                .as_ref()
                .map_or_default(|vim| vim.visual_ranges(&self.doc)),
            Some(VisualShape::Block { .. }) => Vec::new(),
            None if self.vim.is_some() => Vec::new(),
            None => std::iter::once(self.doc.sel)
                .chain(self.doc.others.iter().copied())
                .map(super::doc::Selection::range)
                .filter(|range| !range.is_empty())
                .collect(),
        };
        let has_selection = !selections.is_empty() || vim_shape.is_some();
        if !has_selection && let Some(line) = line_at(cursor_line) {
            let top = geometry.line_top(line.ix);
            backgrounds.push(fill(
                Bounds::from_corners(
                    point(bounds.left(), top),
                    point(bounds.right(), top + line_height),
                ),
                c.muted.opacity(0.5),
            ));
        }

        // Search matches, then selections.
        let matches = search_regex
            .map_or_default(|regex| super::vim::matches_in(text, &regex, visible.clone()));
        for found in &matches {
            for (line, x1, x2) in range_spans(&lines, found, char_width) {
                if x2 > x1 {
                    backgrounds.push(fill(geometry.rect(line.ix, x1, x2), syntax.search_match));
                }
            }
        }
        for range in &self.flash_ranges_now() {
            for (line, x1, x2) in range_spans(&lines, range, char_width) {
                if x2 > x1 {
                    backgrounds.push(fill(geometry.rect(line.ix, x1, x2), syntax.yank));
                }
            }
        }
        if let Some(range) = &current_match {
            for (line, x1, x2) in range_spans(&lines, range, char_width) {
                if x2 > x1 {
                    backgrounds.push(outline(
                        geometry.rect(line.ix, x1, x2),
                        c.ring,
                        gpui::BorderStyle::Solid,
                    ));
                }
            }
        }
        let selection_color = c.primary.opacity(0.2);
        for range in &selections {
            for (line, x1, x2) in range_spans(&lines, range, char_width) {
                if x2 > x1 {
                    backgrounds.push(fill(geometry.rect(line.ix, x1, x2), selection_color));
                }
            }
        }
        if let Some(VisualShape::Block { rows, cols }) = &vim_shape {
            for line in &lines {
                if !rows.contains(&line.row) {
                    continue;
                }
                let base = buffer.display_col(line.start, tab);
                let x1 = char_width * cols.start.saturating_sub(base) as f32;
                let x2 = if cols.end == usize::MAX {
                    line.shaped.width() + char_width / 2.
                } else {
                    char_width * cols.end.saturating_sub(base) as f32
                };
                if x2 > x1 {
                    backgrounds.push(fill(geometry.rect(line.ix, x1, x2), selection_color));
                }
            }
        }

        let focused = self.focus_handle.is_focused(window);
        if focused && let Some((open, close)) = matching_bracket(text, head) {
            for offset in [open, close] {
                if let Some(line) = line_at(self.display.line_of(&self.doc, offset))
                    && line.fold_end.is_none()
                {
                    let (x1, x2) = (line.x_for(offset), line.x_for(offset + 1));
                    backgrounds.push(outline(
                        geometry.rect(line.ix, x1, x2),
                        c.ring,
                        gpui::BorderStyle::Solid,
                    ));
                }
            }
        }

        let mut squiggles = Vec::new();
        for (range, color) in self.diagnostic_underlines(cx) {
            if range.end < visible.start || range.start > visible.end {
                continue;
            }
            for (line, x1, x2) in range_spans(&lines, &range, char_width) {
                let bottom = geometry.line_top(line.ix) + line_height - px(3.);
                squiggles.push((
                    point(geometry.x(x1), bottom),
                    (x2 - x1).max(char_width),
                    color,
                ));
            }
        }

        // Indent guides: a blank line takes the next non-blank line's indentation.
        let guide_color = c.border;
        let indent_cols = |row: usize| {
            let text = buffer.line(row);
            (!text.trim().is_empty()).then(|| super::buffer::display_width(buffer.indent(row), tab))
        };
        for line in lines.iter().filter(|line| line.first) {
            let cols = indent_cols(line.row)
                .or_else(|| (line.row + 1..(line.row + 200).min(line_count)).find_map(indent_cols));
            let Some(cols) = cols else { continue };
            let top = geometry.line_top(line.ix);
            for col in (0..cols).step_by(tab.max(1)) {
                let x = geometry.x(char_width * col as f32);
                if x >= text_bounds.left() {
                    backgrounds.push(fill(
                        Bounds::new(point(x, top), size(px(1.), line_height)),
                        guide_color,
                    ));
                }
            }
        }

        if focused && self.doc.sel.is_empty() && self.doc.others.is_empty() {
            let word = self.doc.word_at(head);
            let text_word = buffer.slice(word.clone());
            if text_word.chars().count() >= 2 && text_word.chars().all(super::text::is_word_char) {
                let pattern = format!(r"\b{}\b", regex::escape(text_word));
                if let Ok(regex) = regex::Regex::new(&pattern) {
                    let found = super::vim::matches_in(text, &regex, visible.clone());
                    if found.len() > 1 && found.len() < 500 {
                        let color = c.primary.opacity(0.1);
                        for range in &found {
                            for (line, x1, x2) in range_spans(&lines, range, char_width) {
                                if x2 > x1 {
                                    backgrounds.push(fill(geometry.rect(line.ix, x1, x2), color));
                                }
                            }
                        }
                    }
                }
            }
        }

        let cursor_row = buffer.row(head);
        let mut gutter = Vec::new();
        let mut fold_icons = Vec::new();
        let mut chips = Vec::new();
        let marker_x = bounds.left() + gutter_width - char_width * 3.;
        for line in &lines {
            let top = geometry.line_top(line.ix);
            if self.line_numbers && line.first {
                let current = line.row == cursor_row;
                let number = if self.relative_line_numbers && !current {
                    line.row.abs_diff(cursor_row)
                } else {
                    line.row + 1
                };
                let label = number.to_string();
                let color = if current {
                    c.foreground
                } else {
                    c.muted_foreground
                };
                let shaped = shape(label.clone(), &[run(label.len(), &font, color)]);
                let x = marker_x - char_width * 0.5 - shaped.width();
                gutter.push((point(x, top), shaped));
            }
            // Fold chevrons: always on a closed fold, on foldable rows while the mouse is over the gutter.
            let icon = if line.fold_end.is_some() {
                Some(IconName::ChevronRight)
            } else if line.first && foldable.contains(&line.row) {
                Some(IconName::ChevronDown)
            } else {
                None
            };
            if let Some(icon) = icon {
                let side = (line_height * 0.8).min(char_width * 3.);
                let bounds = Bounds::new(
                    point(
                        marker_x + (char_width * 3. - side) / 2.,
                        top + (line_height - side) / 2.,
                    ),
                    size(side, side),
                );
                let color = if self.gutter_hovered {
                    c.foreground
                } else {
                    c.muted_foreground
                };
                fold_icons.push((bounds, icon, color));
            }
            if let Some(fold_end) = line.fold_end {
                let label = format!(" ⋯ {} lines ", fold_end - line.row);
                let shaped = shape(
                    label.clone(),
                    &[run(label.len(), &font, c.muted_foreground)],
                );
                let x = geometry.x(line.shaped.width() + char_width);
                backgrounds.push(fill(
                    Bounds::new(
                        point(x, top + px(2.)),
                        size(shaped.width(), line_height - px(4.)),
                    ),
                    c.muted,
                ));
                chips.push((point(x, top), shaped));
            }
        }

        let mut overlays = Vec::new();
        let mut cursor_glyphs = Vec::new();
        let shape_kind = self
            .vim
            .as_ref()
            .map_or(CursorShape::Bar, super::vim::Vim::cursor_shape);
        let in_cmdline = self.vim.as_ref().is_some_and(|vim| vim.cmdline().is_some());
        let show = if focused {
            !in_cmdline && (self.cursor_visible || shape_kind == CursorShape::Block)
        } else {
            self.vim.is_some()
        };
        let carets: Vec<usize> = if show {
            std::iter::once(head)
                .chain(self.doc.others.iter().map(|sel| sel.head))
                .collect()
        } else {
            Vec::new()
        };
        for caret in carets {
            let Some(line) = line_at(self.display.line_of(&self.doc, caret)) else {
                continue;
            };
            let x = line.x_for(caret);
            let next = buffer.next_grapheme(caret).min(line.end);
            let width = if next > caret {
                (line.x_for(next) - x).max(px(1.))
            } else {
                char_width
            };
            /*
             * On a tab, a block or underline covers one column: the tab's
             * last, as in Vim (the bar stays at its start).
             */
            let on_tab = buffer.slice(caret..next) == "\t" && width > char_width;
            let (x, width) = if on_tab && shape_kind != CursorShape::Bar {
                (x + width - char_width, char_width)
            } else {
                (x, width)
            };
            let top = geometry.line_top(line.ix);
            let left = geometry.x(x);
            match shape_kind {
                CursorShape::Bar => {
                    overlays.push(fill(
                        Bounds::new(point(left, top), size(px(2.), line_height)),
                        c.foreground,
                    ));
                }
                CursorShape::Underline => {
                    overlays.push(fill(
                        Bounds::new(point(left, top + line_height - px(2.)), size(width, px(2.))),
                        c.foreground,
                    ));
                }
                CursorShape::Block if !focused => {
                    overlays.push(outline(
                        Bounds::new(point(left, top), size(width, line_height)),
                        c.muted_foreground,
                        gpui::BorderStyle::Solid,
                    ));
                }
                CursorShape::Block => {
                    overlays.push(fill(
                        Bounds::new(point(left, top), size(width, line_height)),
                        c.foreground,
                    ));
                    if next > caret {
                        let glyph = buffer.slice(caret..next).replace('\t', " ");
                        let shaped = shape(glyph.clone(), &[run(glyph.len(), &font, c.background)]);
                        cursor_glyphs.push((point(left, top), shaped));
                    }
                }
            }
        }
        if let Some(marked) = &self.marked_range {
            for (line, x1, x2) in range_spans(&lines, marked, char_width) {
                let bottom = geometry.line_top(line.ix) + line_height - px(3.);
                overlays.push(fill(
                    Bounds::from_corners(
                        point(geometry.x(x1), bottom),
                        point(geometry.x(x2), bottom + px(1.)),
                    ),
                    c.foreground,
                ));
            }
        }

        let max_scroll = self.max_scroll_y;
        let scrollbar = (max_scroll > Pixels::ZERO).then(|| {
            Bounds::new(
                point(text_bounds.right() - SCROLLBAR_WIDTH, text_bounds.top()),
                size(SCROLLBAR_WIDTH, text_bounds.size.height),
            )
        });
        let mut scrollbar_quads = Vec::new();
        if let Some(track) = scrollbar {
            let height = track.size.height;
            let thumb_height = (height * (height / (content + height - line_height))).max(px(24.));
            let progress = (scroll.y / max_scroll.max(px(1.))).clamp(0., 1.);
            let thumb_top = track.top() + (height - thumb_height) * progress;
            let alpha = if self.scroll_drag { 0.5 } else { 0.3 };
            scrollbar_quads.push(fill(
                Bounds::new(
                    point(track.left() + px(2.), thumb_top),
                    size(SCROLLBAR_WIDTH - px(4.), thumb_height),
                ),
                c.muted_foreground.opacity(alpha),
            ));
            let per_line = height / total as f32;
            for (range, color) in self.diagnostic_underlines(cx) {
                let line = self.display.line_of(&self.doc, range.start);
                scrollbar_quads.push(fill(
                    Bounds::new(
                        point(track.left() + px(2.), track.top() + per_line * line as f32),
                        size(SCROLLBAR_WIDTH - px(4.), px(2.)),
                    ),
                    color,
                ));
            }
        }

        Prepared {
            layout: Some(EditorLayout {
                text_bounds,
                line_height,
                char_width,
                lines,
                scrollbar,
                max_scroll,
            }),
            scroll,
            backgrounds,
            gutter,
            fold_icons,
            chips,
            squiggles,
            overlays,
            cursor_glyphs,
            scrollbar: scrollbar_quads,
        }
    }
}

impl Element for EditorElement {
    type RequestLayoutState = ();
    type PrepaintState = Prepared;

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
        style.size.height = relative(1.).into();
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
        self.editor
            .update(cx, |editor, cx| editor.prepare(bounds, window, cx))
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut Self::RequestLayoutState,
        prepared: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(layout) = prepared.layout.take() else {
            return;
        };
        let focus_handle = self.editor.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(layout.text_bounds, self.editor.clone()),
            cx,
        );
        let line_height = layout.line_height;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            for quad in prepared.backgrounds.drain(..) {
                window.paint_quad(quad);
            }
            for (origin, label) in &prepared.gutter {
                label
                    .paint(*origin, line_height, TextAlign::Left, None, window, cx)
                    .ok();
            }
            for (bounds, icon, color) in prepared.fold_icons.drain(..) {
                // Only fails for a missing asset; the gutter just lacks the icon.
                window
                    .paint_svg(
                        bounds,
                        icon.path().into(),
                        None,
                        TransformationMatrix::unit(),
                        color,
                        cx,
                    )
                    .ok();
            }
        });
        let text_bounds = layout.text_bounds;
        let scroll = prepared.scroll;
        window.with_content_mask(
            Some(ContentMask {
                bounds: text_bounds,
            }),
            |window| {
                for line in &layout.lines {
                    let origin = point(
                        text_bounds.left() - scroll.x,
                        text_bounds.top() + line_height * line.ix as f32 - scroll.y,
                    );
                    // Painting only fails if glyph rasterization fails; nothing to recover.
                    line.shaped
                        .paint(origin, line_height, TextAlign::Left, None, window, cx)
                        .ok();
                }
                for (origin, chip) in &prepared.chips {
                    chip.paint(*origin, line_height, TextAlign::Left, None, window, cx)
                        .ok();
                }
                for (origin, width, color) in prepared.squiggles.drain(..) {
                    window.paint_underline(
                        origin,
                        width,
                        &UnderlineStyle {
                            color: Some(color),
                            thickness: px(1.),
                            wavy: true,
                        },
                    );
                }
                for quad in prepared.overlays.drain(..) {
                    window.paint_quad(quad);
                }
                for (origin, glyph) in prepared.cursor_glyphs.drain(..) {
                    glyph
                        .paint(origin, line_height, TextAlign::Left, None, window, cx)
                        .ok();
                }
                for quad in prepared.scrollbar.drain(..) {
                    window.paint_quad(quad);
                }
            },
        );
        let popups_moved = self.editor.update(cx, |editor, _| {
            editor.last_layout = Some(layout);
            editor.popups_moved()
        });
        /*
         * Popups were placed with the previous layout: place them again on
         * the next frame rather than on the next unrelated render (the
         * caret blink). A notify during paint would be dropped.
         */
        if popups_moved {
            let editor = self.editor.clone();
            window.on_next_frame(move |_, cx| editor.update(cx, |_, cx| cx.notify()));
        }
    }
}
