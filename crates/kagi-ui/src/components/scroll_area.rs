/*!
 * Scroll area: a scroll container with thin, themed scrollbars drawn over
 * its content.
 */

use std::rc::Rc;

use gpui::{
    AnyElement, App, Axis, Bounds, ElementId, Entity, Hitbox, HitboxBehavior, IntoElement,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, ScrollHandle,
    StyleRefinement, Window, canvas, div, fill, point, prelude::*, px, size,
};

use crate::styled::ScrollContainExt;
use crate::theme::{ActiveTheme, Radius};

const TRACK: Pixels = px(8.);

const TRACK_PAD: Pixels = px(2.);

/// Shortest a thumb gets, so it stays grabbable over very long content.
const MIN_THUMB: Pixels = px(20.);

/**
 * When a [`ScrollArea`] shows its scrollbars. A scrollbar only ever shows
 * when its content overflows.
 */
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollbarVisibility {
    /// While the pointer is over the area, or a thumb is being dragged.
    #[default]
    Hover,
    /// Whenever the content overflows.
    Always,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Axes {
    Vertical,
    Horizontal,
    Both,
}

impl Axes {
    fn has(self, axis: Axis) -> bool {
        match self {
            Self::Vertical => axis == Axis::Vertical,
            Self::Horizontal => axis == Axis::Horizontal,
            Self::Both => true,
        }
    }
}

#[derive(Clone, Copy)]
struct Drag {
    axis: Axis,
    grab: Pixels,
}

#[derive(Default)]
struct ScrollAreaState {
    handle: ScrollHandle,
    drag: Option<Drag>,
    /**
     * Hover as of the last paint, so a pointer move only redraws when it
     * changes what's shown.
     */
    hovered: bool,
    hovered_track: Option<Axis>,
}

/**
 * A scroll container with styled scrollbars: thin tracks over the right
 * and bottom edges whose thumbs follow the scroll and can be dragged, or
 * clicked beside to jump there. The wheel scrolls it as usual and stays
 * inside it while it has room to move. Size it like a `div`; children are
 * laid out in a column.
 *
 * ```ignore
 * ScrollArea::new("tags")
 *     .h(px(200.))
 *     .children(tags.iter().map(|tag| Label::new(tag.clone())))
 * ```
 */
#[derive(IntoElement)]
pub struct ScrollArea {
    id: ElementId,
    axes: Axes,
    visibility: ScrollbarVisibility,
    handle: Option<ScrollHandle>,
    style: StyleRefinement,
    children: Vec<AnyElement>,
}

impl ScrollArea {
    /// A vertically scrolling area.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            axes: Axes::Vertical,
            visibility: ScrollbarVisibility::default(),
            handle: None,
            style: StyleRefinement::default(),
            children: Vec::new(),
        }
    }

    /**
     * Scrolls sideways only. Children are laid out in a column that is as
     * wide as its widest child; put a row in it for a horizontal strip.
     */
    #[must_use]
    pub fn horizontal(mut self) -> Self {
        self.axes = Axes::Horizontal;
        self
    }

    /// Scrolls both ways.
    #[must_use]
    pub fn both(mut self) -> Self {
        self.axes = Axes::Both;
        self
    }

    /// When the scrollbars show (default: on hover).
    #[must_use]
    pub fn scrollbars(mut self, visibility: ScrollbarVisibility) -> Self {
        self.visibility = visibility;
        self
    }

    /**
     * Uses `handle` for the scroll, so the caller can read or set the
     * offset (`scroll_to_item`, `set_offset`, ...).
     */
    #[must_use]
    pub fn track_scroll(mut self, handle: &ScrollHandle) -> Self {
        self.handle = Some(handle.clone());
        self
    }
}

impl Styled for ScrollArea {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl ParentElement for ScrollArea {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for ScrollArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.id.clone(), cx, |_, _| ScrollAreaState::default());
        let handle = self.handle.unwrap_or_else(|| state.read(cx).handle.clone());
        let axes = self.axes;

        let content = div().flex().flex_col().flex_none();
        let content = if axes == Axes::Vertical {
            content.w_full()
        } else {
            content.min_w_full()
        };
        let viewport = div()
            .id("viewport")
            .size_full()
            .flex()
            .items_start()
            .contain_scroll(&handle)
            .child(content.children(self.children));
        let viewport = match axes {
            Axes::Vertical => viewport.overflow_y_scroll(),
            Axes::Horizontal => viewport.overflow_x_scroll(),
            Axes::Both => viewport.overflow_scroll(),
        };

        let mut root = div().id(self.id).relative().overflow_hidden();
        root.style().refine(&self.style);
        root.child(viewport)
            .child(scrollbars(state, handle, axes, self.visibility))
    }
}

#[derive(Clone)]
struct Bar {
    axis: Axis,
    track: Bounds<Pixels>,
    thumb: Bounds<Pixels>,
    /// Scroll room along the axis.
    max: Pixels,
    hitbox: Hitbox,
}

impl Bar {
    /**
     * Scrolls so the thumb starts at `start` (window coordinates along
     * the axis), keeping the other axis where it is.
     */
    fn scroll_thumb_to(&self, start: Pixels, handle: &ScrollHandle) {
        let track = along_size(self.track.size, self.axis);
        let thumb = along_size(self.thumb.size, self.axis);
        let scrolled = scroll_for_thumb(
            start - along(self.track.origin, self.axis),
            track,
            thumb,
            self.max,
        );
        let mut offset = handle.offset();
        match self.axis {
            Axis::Vertical => offset.y = -scrolled,
            Axis::Horizontal => offset.x = -scrolled,
        }
        handle.set_offset(offset);
    }
}

/**
 * The thin sideways scrollbar of a scroll container drawn by its owner
 * rather than as a [`ScrollArea`] (one holding a list that scrolls up and
 * down itself): over the bottom edge of the `relative` parent it shares
 * with that container, following `handle`, shown on hover.
 */
pub(crate) fn horizontal_scrollbar(
    id: impl Into<ElementId>,
    handle: &ScrollHandle,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let state = window.use_keyed_state(id.into(), cx, |_, _| ScrollAreaState::default());
    scrollbars(
        state,
        handle.clone(),
        Axes::Horizontal,
        ScrollbarVisibility::Hover,
    )
}

/**
 * The scrollbars, as a canvas over the whole area. It's painted after the
 * viewport, so the handle's bounds and scroll room are this frame's.
 */
fn scrollbars(
    state: Entity<ScrollAreaState>,
    handle: ScrollHandle,
    axes: Axes,
    visibility: ScrollbarVisibility,
) -> impl IntoElement {
    let measured = handle.clone();
    canvas(
        move |bounds, window, _| {
            let area = window.insert_hitbox(bounds, HitboxBehavior::Normal);
            (area, Rc::new(layout_bars(bounds, &measured, axes, window)))
        },
        move |_, (area, bars), window, cx| {
            let (hovered, over_track) = hover(&area, &bars, window);
            let drag = state.update(cx, |state, _| {
                state.hovered = hovered;
                state.hovered_track = over_track;
                state.drag
            });
            if visibility == ScrollbarVisibility::Always || hovered || drag.is_some() {
                let active = drag.map(|drag| drag.axis).or(over_track);
                paint_thumbs(&bars, active, window, cx);
            }
            listen(area, bars, state, handle, window);
        },
    )
    .absolute()
    .inset_0()
}

fn layout_bars(
    bounds: Bounds<Pixels>,
    handle: &ScrollHandle,
    axes: Axes,
    window: &mut Window,
) -> Vec<Bar> {
    let max = handle.max_offset();
    let offset = handle.offset();
    let shows = |axis| axes.has(axis) && along(max, axis) > Pixels::ZERO;
    let (vertical, horizontal) = (shows(Axis::Vertical), shows(Axis::Horizontal));
    // With both bars, the bottom-right corner is left empty.
    let corner = |other: bool| if other { TRACK } else { Pixels::ZERO };
    let mut tracks = Vec::new();
    if vertical {
        tracks.push((
            Axis::Vertical,
            Bounds::new(
                point(bounds.right() - TRACK, bounds.top()),
                size(TRACK, bounds.size.height - corner(horizontal)),
            ),
        ));
    }
    if horizontal {
        tracks.push((
            Axis::Horizontal,
            Bounds::new(
                point(bounds.left(), bounds.bottom() - TRACK),
                size(bounds.size.width - corner(vertical), TRACK),
            ),
        ));
    }
    tracks
        .into_iter()
        .map(|(axis, track)| {
            let max = along(max, axis);
            let (start, len) = thumb_span(
                along_size(track.size, axis),
                along_size(bounds.size, axis),
                max,
                -along(offset, axis),
            );
            let thumb = match axis {
                Axis::Vertical => Bounds::new(
                    point(track.left() + TRACK_PAD, track.top() + start),
                    size(TRACK - TRACK_PAD * 2., len),
                ),
                Axis::Horizontal => Bounds::new(
                    point(track.left() + start, track.top() + TRACK_PAD),
                    size(len, TRACK - TRACK_PAD * 2.),
                ),
            };
            // The wheel still reaches the content under a track.
            let hitbox = window.insert_hitbox(track, HitboxBehavior::BlockMouseExceptScroll);
            Bar {
                axis,
                track,
                thumb,
                max,
                hitbox,
            }
        })
        .collect()
}

fn paint_thumbs(bars: &[Bar], active: Option<Axis>, window: &mut Window, cx: &App) {
    let theme = cx.theme();
    // `Full` is a huge radius; a quad needs it capped.
    let radius = theme
        .radius(Radius::Full)
        .min((TRACK - TRACK_PAD * 2.) / 2.);
    for bar in bars {
        let color = if active == Some(bar.axis) {
            theme.colors.muted_foreground.opacity(0.5)
        } else {
            theme.colors.border
        };
        window.paint_quad(fill(bar.thumb, color).corner_radii(radius));
    }
}

/**
 * Mouse handling for this frame. Pressing a thumb drags it; pressing
 * beside it centers the thumb on the pointer and drags from there.
 */
fn listen(
    area: Hitbox,
    bars: Rc<Vec<Bar>>,
    state: Entity<ScrollAreaState>,
    handle: ScrollHandle,
    window: &mut Window,
) {
    window.on_mouse_event({
        let (bars, state, handle) = (bars.clone(), state.clone(), handle.clone());
        move |event: &MouseDownEvent, phase, window, cx| {
            if !phase.bubble() || event.button != MouseButton::Left {
                return;
            }
            let Some(bar) = bars.iter().find(|bar| bar.hitbox.is_hovered(window)) else {
                return;
            };
            let pointer = along(event.position, bar.axis);
            let thumb_start = along(bar.thumb.origin, bar.axis);
            let thumb_len = along_size(bar.thumb.size, bar.axis);
            let grab = if pointer >= thumb_start && pointer <= thumb_start + thumb_len {
                pointer - thumb_start
            } else {
                thumb_len / 2.
            };
            let axis = bar.axis;
            state.update(cx, |state, _| state.drag = Some(Drag { axis, grab }));
            bar.scroll_thumb_to(pointer - grab, &handle);
            cx.stop_propagation();
            window.refresh();
        }
    });
    window.on_mouse_event({
        let state = state.clone();
        move |event: &MouseMoveEvent, phase, window, cx| {
            if !phase.bubble() {
                return;
            }
            let last = state.read(cx);
            if let Some(drag) = last.drag {
                // Released outside the window: the up never came.
                if !event.dragging() {
                    state.update(cx, |state, _| state.drag = None);
                } else if let Some(bar) = bars.iter().find(|bar| bar.axis == drag.axis) {
                    bar.scroll_thumb_to(along(event.position, drag.axis) - drag.grab, &handle);
                }
                window.refresh();
                return;
            }
            if (last.hovered, last.hovered_track) != hover(&area, &bars, window) {
                window.refresh();
            }
        }
    });
    window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
        if phase.bubble() && state.read(cx).drag.is_some() {
            state.update(cx, |state, _| state.drag = None);
            window.refresh();
        }
    });
}

/**
 * Whether the pointer is over the area, and over which track. A track
 * hides the area's hitbox under it, so being over one counts as both.
 */
fn hover(area: &Hitbox, bars: &[Bar], window: &Window) -> (bool, Option<Axis>) {
    let track = bars
        .iter()
        .find(|bar| bar.hitbox.is_hovered(window))
        .map(|bar| bar.axis);
    (area.is_hovered(window) || track.is_some(), track)
}

fn along(point: Point<Pixels>, axis: Axis) -> Pixels {
    match axis {
        Axis::Vertical => point.y,
        Axis::Horizontal => point.x,
    }
}

fn along_size(size: gpui::Size<Pixels>, axis: Axis) -> Pixels {
    match axis {
        Axis::Vertical => size.height,
        Axis::Horizontal => size.width,
    }
}

/**
 * The thumb's start and length along a `track` for a `viewport` showing
 * part of content with `max` scroll room, scrolled by `scrolled`. The
 * thumb is to the track what the viewport is to the content.
 */
fn thumb_span(track: Pixels, viewport: Pixels, max: Pixels, scrolled: Pixels) -> (Pixels, Pixels) {
    let len = (track * (viewport / (viewport + max)))
        .max(MIN_THUMB)
        .min(track);
    let progress = if max > Pixels::ZERO {
        (scrolled / max).clamp(0., 1.)
    } else {
        0.
    };
    ((track - len) * progress, len)
}

/**
 * The scroll that puts a thumb of length `thumb` at `start` along the
 * track: the inverse of [`thumb_span`].
 */
fn scroll_for_thumb(start: Pixels, track: Pixels, thumb: Pixels, max: Pixels) -> Pixels {
    let room = track - thumb;
    if room <= Pixels::ZERO {
        return Pixels::ZERO;
    }
    max * (start / room).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;

    #[test]
    fn thumb_matches_the_visible_share_and_inverts() {
        let (start, len) = thumb_span(px(100.), px(100.), px(300.), px(150.));
        assert_eq!(len, px(25.));
        assert_eq!(start, px(37.5));
        assert_eq!(scroll_for_thumb(start, px(100.), len, px(300.)), px(150.));
        assert_eq!(
            thumb_span(px(100.), px(100.), px(9900.), px(0.)).1,
            MIN_THUMB
        );
        assert_eq!(
            scroll_for_thumb(px(-10.), px(100.), px(20.), px(50.)),
            px(0.)
        );
        assert_eq!(
            scroll_for_thumb(px(500.), px(100.), px(20.), px(50.)),
            px(50.)
        );
    }

    /**
     * A 200x100 area over 1000px of content: 900px of room, and a thumb
     * at its 20px minimum on the right edge.
     */
    struct Tall {
        handle: ScrollHandle,
    }

    impl Render for Tall {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().size_full().child(
                ScrollArea::new("area")
                    .track_scroll(&self.handle)
                    .w(px(200.))
                    .h(px(100.))
                    .child(div().h(px(1000.))),
            )
        }
    }

    fn tall(cx: &mut TestAppContext) -> (ScrollHandle, &mut VisualTestContext) {
        cx.update(crate::init);
        let handle = ScrollHandle::new();
        let view_handle = handle.clone();
        let (_, cx) = cx.add_window_view(|_, _| Tall {
            handle: view_handle,
        });
        cx.run_until_parked();
        assert_eq!(handle.max_offset().y, px(900.));
        (handle, cx)
    }

    #[gpui::test]
    fn dragging_the_thumb_scrolls(cx: &mut TestAppContext) {
        let (handle, cx) = tall(cx);
        let (button, none) = (MouseButton::Left, Modifiers::default());
        /*
         * Grab the thumb 5px down and move it to start at 40 of its 80px
         * of travel: halfway.
         */
        cx.simulate_mouse_down(point(px(195.), px(5.)), button, none);
        cx.simulate_mouse_move(point(px(195.), px(25.)), button, none);
        cx.simulate_mouse_move(point(px(150.), px(45.)), button, none);
        cx.simulate_mouse_up(point(px(150.), px(45.)), button, none);
        cx.run_until_parked();
        assert_eq!(handle.offset().y, px(-450.));

        cx.simulate_mouse_move(point(px(195.), px(90.)), None, none);
        cx.run_until_parked();
        assert_eq!(handle.offset().y, px(-450.));
    }

    #[gpui::test]
    fn clicking_the_track_jumps_there(cx: &mut TestAppContext) {
        let (handle, cx) = tall(cx);
        // The thumb centers on the pointer: 90 - 10 puts it at the end.
        cx.simulate_click(point(px(195.), px(90.)), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(handle.offset().y, px(-900.));
        cx.simulate_click(point(px(195.), px(2.)), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(handle.offset().y, px(0.));
        cx.simulate_click(point(px(100.), px(50.)), Modifiers::default());
        cx.run_until_parked();
        assert_eq!(handle.offset().y, px(0.));
    }
}
