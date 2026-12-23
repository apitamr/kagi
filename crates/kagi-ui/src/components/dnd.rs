/*!
 * The pieces every drag and drop in the library shares.
 *
 * A drag's payload names its owner (a list's id, a tree's entity id), so lists never take each other's rows.
 * GPUI sends `on_drag_move` to every element while a drag of that payload type is active, so
 * [`DropZoneExt::drop_zone`] only calls `over` for the element the pointer is inside.
 */

mod place;

use std::rc::Rc;

use gpui::{
    App, Bounds, Context, Div, Hsla, InteractiveElement, IntoElement, Pixels, Point, Render,
    SharedString, StatefulInteractiveElement, Window, div, prelude::*, px,
};

pub use self::place::DropPlace;
pub(crate) use self::place::{halves, zone};
use crate::{
    styled::StyledExt,
    theme::{ActiveTheme, Radius},
};

/// The small box that follows the pointer while something is dragged.
pub(crate) struct DragGhost(pub SharedString);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = cx.theme().colors;
        div()
            .px_3()
            .py_1p5()
            .bg(c.popover)
            .text_color(c.popover_foreground)
            .border_1()
            .border_color(c.ring)
            .radius(Radius::Md, cx)
            .child(self.0.clone())
    }
}

/// A drag that shows nothing under the pointer (its result is drawn in place).
pub(crate) struct NoGhost;

impl Render for NoGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

/// The 2 px line marking the gap a drop would land in, at the top or bottom edge of a `relative` row.
pub(crate) fn drop_line(color: Hsla, top: bool, inset: Pixels) -> Div {
    div()
        .absolute()
        .left(inset)
        .right_0()
        .h(px(2.))
        .bg(color)
        .when(top, |this| this.top(px(-1.)))
        .when(!top, |this| this.bottom(px(-1.)))
}

/// Makes an element start a drag.
pub(crate) trait DragSourceExt: StatefulInteractiveElement + Sized {
    /// Dragging this element carries `payload` and shows `label` at the pointer.
    fn drag_source<T: 'static>(self, payload: T, label: SharedString) -> Self {
        self.on_drag(payload, move |_, _, _, cx| {
            cx.new(|_| DragGhost(label.clone()))
        })
    }
}

impl<E: StatefulInteractiveElement> DragSourceExt for E {}

/// Makes an element a drop target.
pub(crate) trait DropZoneExt: InteractiveElement + Sized {
    /**
     * Takes drags carrying a `T` that `accept` allows. `over` runs on every
     * pointer move inside the element during such a drag, with the pointer
     * and the element's bounds; `drop` runs on release over it.
     */
    fn drop_zone<T: Clone + 'static>(
        self,
        accept: impl Fn(&T) -> bool + 'static,
        over: impl Fn(&T, Point<Pixels>, Bounds<Pixels>, &mut Window, &mut App) + 'static,
        drop: impl Fn(&T, &mut Window, &mut App) + 'static,
    ) -> Self {
        let accept = Rc::new(accept);
        let (accept_drag, accept_move, accept_drop) = (accept.clone(), accept.clone(), accept);
        self.can_drop(move |any, _, _| any.downcast_ref::<T>().is_some_and(|d| accept_drag(d)))
            .on_drag_move::<T>(move |event, window, cx| {
                let (pointer, bounds) = (event.event.position, event.bounds);
                if !bounds.contains(&pointer) {
                    return;
                }
                let payload = event.drag(cx).clone();
                if accept_move(&payload) {
                    over(&payload, pointer, bounds, window, cx);
                }
            })
            .on_drop::<T>(move |payload, window, cx| {
                if accept_drop(payload) {
                    drop(payload, window, cx);
                }
            })
    }
}

impl<E: InteractiveElement> DropZoneExt for E {}
