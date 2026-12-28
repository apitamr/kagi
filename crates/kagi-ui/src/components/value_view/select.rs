/*!
 * Selecting read-only text with the mouse: what a [`super::ValueView`] and a
 * [`super::JsonText`] share. Ends are a line and a byte in it, so a selection
 * holds while lines scroll out of view or fold.
 */

use std::{cell::RefCell, collections::BTreeMap, ops::Range, rc::Rc, time::Duration};

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, Div, Entity, FocusHandle, KeyBinding,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString,
    StyledText, Task, TextLayout, Window, canvas, div, fill, prelude::*, px,
};

use super::{
    Line,
    bytes::{hex_text, row, row_count},
};
use crate::{
    components::{input::text::word_range, rich_text::selection_rects},
    edit::{Copy, SelectAll},
    theme::ActiveTheme,
};

const KEY_CONTEXT: &str = "SelectableText";

pub(crate) fn init(cx: &mut App) {
    let context = Some(KEY_CONTEXT);
    cx.bind_keys([
        KeyBinding::new(secondary!("c"), Copy, context),
        KeyBinding::new(secondary!("a"), SelectAll, context),
    ]);
}

/// A line's index and a byte offset in it.
type Pos = (usize, usize);

/// How often a drag held outside the area scrolls it.
const SCROLL_EVERY: Duration = Duration::from_millis(30);
/// The most it scrolls at a time: less than a view, so the rows ahead are measured.
const SCROLL_MOST: Pixels = px(40.);
/// Lines compared around a selection, to find it again among repeated ones.
const AROUND: usize = 20;

/// Scrolls what holds the lines by a distance, down when positive.
type Scroll = Rc<dyn Fn(Pixels, &mut App)>;

/// The text selected from.
#[derive(Clone)]
pub(super) enum Lines {
    Text(Rc<[Line]>),
    /// Bytes, a line being a row of their hex: written when asked for, as they may be many.
    Hex(Rc<[u8]>),
}

impl Lines {
    fn len(&self) -> usize {
        match self {
            Self::Text(lines) => lines.len(),
            Self::Hex(bytes) => row_count(bytes.len()),
        }
    }

    fn text(&self, ix: usize) -> Option<SharedString> {
        match self {
            Self::Text(lines) => Some(lines.get(ix)?.text.clone()),
            Self::Hex(bytes) => (ix < self.len()).then(|| hex_text(row(bytes, ix)).into()),
        }
    }

    fn continues(&self, ix: usize) -> bool {
        matches!(self, Self::Text(lines) if lines.get(ix).is_some_and(|line| line.continues))
    }
}

/**
 * Where line `start` of `old` is in `new`, the lines to `end` with it: the nearest place reading
 * the same with the lines around, else with its own record (JSON's items, indented once), as the
 * ones beside may have changed, else where it was. The first and last line, and a comma after a
 * record, don't count: they change with the records beside.
 */
fn moved(old: &[Line], new: &[Line], start: usize, end: usize) -> Option<usize> {
    let same = |(line, wanted): (&Line, &Line)| {
        line.text.trim_end_matches(',') == wanted.text.trim_end_matches(',')
    };
    let find = |from: usize, to: usize| {
        let wanted = old.get(from..=to)?;
        new.windows(wanted.len())
            .enumerate()
            .filter(|(_, lines)| lines.iter().zip(wanted).all(same))
            .map(|(at, _)| at + start - from)
            .min_by_key(|at| at.abs_diff(start))
    };
    let edge = |ix: &usize| {
        let inner = old.get(*ix).and_then(|line| line.text.strip_prefix("  "));
        inner.is_some_and(|text| !text.starts_with(' '))
    };
    find(
        start.saturating_sub(AROUND).max(1).min(start),
        (end + AROUND).min(old.len().saturating_sub(2)).max(end),
    )
    .or_else(|| {
        find(
            (0..=start).rev().find(edge).unwrap_or(start),
            (end..old.len()).find(edge).unwrap_or(end),
        )
    })
    .or_else(|| {
        let (now, wanted) = (new.get(start..=end)?, old.get(start..=end)?);
        now.iter().zip(wanted).all(same).then_some(start)
    })
}

/**
 * A selection of read-only text: its lines, which part of them is selected, and the mouse and
 * keys doing it. [`Self::area`] is the element holding what draws the lines.
 */
pub struct TextSelection {
    focus: FocusHandle,
    lines: Lines,
    /// Where the selection began and where it is now, in either order.
    ends: Option<(Pos, Pos)>,
    dragging: bool,
    pointer: Point<Pixels>,
    /// How far the pointer is above (negative) or below the area.
    beyond: Pixels,
    /// Scrolls while a drag is held outside.
    scrolling: Option<Task<()>>,
    /// The lines painted in the last frame, for finding the text under the mouse.
    painted: Rc<RefCell<BTreeMap<usize, TextLayout>>>,
}

impl TextSelection {
    /// Nothing to select from yet.
    #[must_use]
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            lines: Lines::Text(Rc::new([])),
            ends: None,
            dragging: false,
            pointer: Point::default(),
            beyond: px(0.),
            scrolling: None,
            painted: Rc::default(),
        }
    }

    /**
     * Selects from `texts`, one after the other, dropping what was selected. Gives the lines
     * each takes, for [`super::JsonText`] to draw.
     */
    pub fn set_texts<'a>(&mut self, texts: impl IntoIterator<Item = &'a str>) -> Vec<Range<usize>> {
        let mut lines = Vec::new();
        let spans = texts
            .into_iter()
            .map(|text| {
                let start = lines.len();
                lines.extend(text.lines().map(|line| Line {
                    text: line.to_owned().into(),
                    tokens: Vec::new(),
                    continues: false,
                }));
                start..lines.len()
            })
            .collect();
        self.set_lines(Lines::Text(lines.into()));
        spans
    }

    /// Other lines are shown: what was selected is gone.
    pub(super) fn set_lines(&mut self, lines: Lines) {
        self.lines = lines;
        self.ends = None;
        self.release();
        self.painted.borrow_mut().clear();
    }

    /// What [`Self::keep`] needs once other lines are set.
    pub(super) fn held(&self) -> (Lines, Option<(Pos, Pos)>, bool) {
        (self.lines.clone(), self.ends, self.dragging)
    }

    /// Selects again what was `held` before the lines changed, where it is now, if it still is.
    pub(super) fn keep(&mut self, (old, ends, dragging): (Lines, Option<(Pos, Pos)>, bool)) {
        let (Lines::Text(old), Lines::Text(new), Some((anchor, head))) = (&old, &self.lines, ends)
        else {
            return;
        };
        let start = anchor.min(head).0;
        let Some(at) = moved(old, new, start, anchor.max(head).0) else {
            return;
        };
        let place = |(line, offset): Pos| {
            let line = line - start + at;
            let len = new.get(line).map_or(0, |line| line.text.len());
            (line, offset.min(len))
        };
        self.ends = Some((place(anchor), place(head)));
        self.dragging = dragging;
    }

    fn release(&mut self) {
        self.dragging = false;
        self.scrolling = None;
    }

    pub(super) fn line_text(&self, ix: usize) -> Option<SharedString> {
        self.lines.text(ix)
    }

    fn range(&self) -> Option<Range<Pos>> {
        let (anchor, head) = self.ends?;
        (anchor != head).then(|| anchor.min(head)..anchor.max(head))
    }

    /// The selected part of line `ix`, and whether the selection goes on past it.
    fn part(&self, ix: usize) -> Option<(Range<usize>, bool)> {
        let Range { start, end } = self.range()?;
        if ix < start.0 || ix > end.0 {
            return None;
        }
        let from = if ix == start.0 { start.1 } else { 0 };
        let to = if ix == end.0 {
            end.1
        } else {
            self.lines.text(ix)?.len()
        };
        Some((from..to, ix < end.0))
    }

    /// The text selected, folded lines included, a long line split over rows joined again.
    pub(super) fn selected(&self) -> Option<String> {
        let range = self.range()?;
        let mut text = String::new();
        for ix in range.start.0..=range.end.0 {
            let (part, more) = self.part(ix)?;
            text.push_str(self.lines.text(ix)?.get(part)?);
            if more && !self.lines.continues(ix) {
                text.push('\n');
            }
        }
        if matches!(self.lines, Lines::Hex(_)) {
            // The last row is padded to the others' width.
            text.truncate(text.trim_end().len());
        }
        Some(text)
    }

    fn at(&self, position: Point<Pixels>) -> Option<Pos> {
        let painted = self.painted.borrow();
        let (ix, layout) = painted
            .iter()
            .find(|(_, layout)| position.y < layout.bounds().bottom())
            .or_else(|| painted.last_key_value())?;
        let (Ok(offset) | Err(offset)) = layout.index_for_position(position);
        Some((*ix, offset))
    }

    fn press(&mut self, event: &MouseDownEvent, cx: &mut Context<Self>) {
        let Some(at) = self.at(event.position) else {
            return;
        };
        let line = self.lines.text(at.0).unwrap_or_default();
        let whole = match event.click_count {
            2 => Some(word_range(&line, at.1)),
            3.. => Some(0..line.len()),
            _ => None,
        };
        self.dragging = whole.is_none();
        self.ends = Some(match (whole, self.ends) {
            (Some(range), _) => ((at.0, range.start), (at.0, range.end)),
            (None, Some((anchor, _))) if event.modifiers.shift => (anchor, at),
            (None, _) => (at, at),
        });
        cx.notify();
    }

    /// Takes the selection to the text under the pointer.
    fn extend(&mut self, cx: &mut Context<Self>) {
        if let (Some(head), Some((anchor, _))) = (self.at(self.pointer), self.ends) {
            let ends = Some((anchor, head));
            if self.ends != ends {
                self.ends = ends;
                cx.notify();
            }
        }
    }

    fn drag(
        &mut self,
        event: &MouseMoveEvent,
        area: Bounds<Pixels>,
        scroll: &Scroll,
        cx: &mut Context<Self>,
    ) {
        let y = event.position.y;
        self.pointer = event.position;
        self.beyond = (y - area.bottom()).max(px(0.)) + (y - area.top()).min(px(0.));
        self.extend(cx);
        if self.beyond == px(0.) {
            self.scrolling = None;
        } else if self.scrolling.is_none() {
            let scroll = scroll.clone();
            self.scrolling = Some(cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(SCROLL_EVERY).await;
                    let scrolled = this.update(cx, |this, cx| {
                        scroll(this.beyond.clamp(-SCROLL_MOST, SCROLL_MOST), cx);
                        this.extend(cx);
                        cx.notify();
                    });
                    if scrolled.is_err() {
                        break;
                    }
                }
            }));
        }
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let last = self.lines.len().saturating_sub(1);
        if let Some(text) = self.lines.text(last) {
            self.ends = Some(((0, 0), (last, text.len())));
            cx.notify();
        }
    }

    /**
     * The element holding the lines, taking the mouse and the keys. `scroll` moves them by a
     * distance (down when positive) while a drag is held above or below it.
     */
    pub fn area(this: &Entity<Self>, scroll: impl Fn(Pixels, &mut App) + 'static, cx: &App) -> Div {
        let state = this.read(cx);
        let (painted, focus) = (state.painted.clone(), state.focus.clone());
        let (pressed, dragged) = (this.clone(), this.clone());
        let (copied, all) = (this.clone(), this.clone());
        let scroll: Scroll = Rc::new(scroll);
        div()
            .relative()
            .track_focus(&state.focus)
            .key_context(KEY_CONTEXT)
            .on_action(move |_: &Copy, _, cx| match copied.read(cx).selected() {
                Some(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
                None => cx.propagate(),
            })
            .on_action(move |_: &SelectAll, _, cx| all.update(cx, Self::select_all))
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                pressed.update(cx, |state, cx| state.press(event, cx));
            })
            // First, so it runs before the lines paint; the window's events, so a drag may leave.
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| {
                        painted.borrow_mut().clear();
                        let released = dragged.clone();
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if !phase.capture() || !dragged.read(cx).dragging {
                                return;
                            }
                            // Without focus, the press was for something in the area: an editor.
                            let held = event.pressed_button == Some(MouseButton::Left)
                                && focus.is_focused(window);
                            dragged.update(cx, |state, cx| {
                                if held {
                                    state.drag(event, bounds, &scroll, cx);
                                } else {
                                    state.release();
                                }
                            });
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase.capture() && released.read(cx).dragging {
                                released.update(cx, |state, _| state.release());
                            }
                        });
                    },
                )
                .absolute()
                .inset_0(),
            )
    }

    /// Line `ix`'s `text`, its selected part marked while the area has focus.
    pub(super) fn line(
        this: &Entity<Self>,
        ix: usize,
        text: StyledText,
        window: &Window,
        cx: &App,
    ) -> Div {
        let state = this.read(cx);
        let part = state.part(ix).filter(|_| state.focus.is_focused(window));
        let color = cx.theme().colors.primary.opacity(0.2);
        let (painted, layout) = (state.painted.clone(), text.layout().clone());
        div()
            .relative()
            .cursor(CursorStyle::IBeam)
            .child(
                canvas(
                    |_, _, _| {},
                    move |_, (), window, _| {
                        if let Some((range, more)) = &part {
                            for rect in selection_rects(&layout, range, *more) {
                                window.paint_quad(fill(rect, color));
                            }
                        }
                        painted.borrow_mut().insert(ix, layout);
                    },
                )
                .absolute()
                .inset_0(),
            )
            .child(text)
    }
}
