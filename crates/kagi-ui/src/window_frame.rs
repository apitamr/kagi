/*!
 * The window's own frame where the app draws it: client-side decorations
 * (GNOME on Wayland, which leaves the frame to the app). A margin the
 * compositor knows is the shadow's (`set_client_inset`), a 1px border and
 * a soft shadow around the content, so a window stands apart from what is
 * behind it, and its edges and corners resize it. A tiled or maximized
 * edge has none of that. With the system's decorations (macOS, Windows, a
 * desktop that draws them) the content is left as it is.
 *
 * The corners stay square: GPUI clips to rectangles, so the content's
 * square corners would show past rounded ones.
 */

use gpui::{
    AnyElement, App, Bounds, BoxShadow, CursorStyle, Decorations, Hitbox, HitboxBehavior,
    IntoElement, MouseButton, Pixels, Point, ResizeEdge, Size, Tiling, Window, canvas, div, hsla,
    point, prelude::*, px,
};

use crate::theme::ActiveTheme;

/**
 * The margin around the window that its shadow is drawn in, and where a
 * press resizes it.
 */
const SHADOW: Pixels = px(10.);

/**
 * `content` in the window's frame when the app draws it (see the module
 * docs); as it is otherwise.
 */
pub(crate) fn framed(content: impl IntoElement, window: &mut Window, cx: &App) -> AnyElement {
    let Decorations::Client { tiling } = window.window_decorations() else {
        window.set_client_inset(px(0.));
        return content.into_any_element();
    };
    window.set_client_inset(SHADOW);
    let resizable = window.is_resizable();
    let border = cx.theme().colors.border;
    div()
        .id("window-frame")
        .size_full()
        .when(!tiling.top, |frame| frame.pt(SHADOW))
        .when(!tiling.bottom, |frame| frame.pb(SHADOW))
        .when(!tiling.left, |frame| frame.pl(SHADOW))
        .when(!tiling.right, |frame| frame.pr(SHADOW))
        .when(resizable, |frame| {
            frame.on_mouse_down(MouseButton::Left, move |event, window, _| {
                let window_size = window.window_bounds().get_bounds().size;
                if let Some(edge) = resize_edge(event.position, window_size, tiling) {
                    window.start_window_resize(edge);
                }
            })
        })
        .child(
            div()
                .size_full()
                .cursor(CursorStyle::Arrow)
                .border_color(border)
                .when(!tiling.top, gpui::Styled::border_t_1)
                .when(!tiling.bottom, gpui::Styled::border_b_1)
                .when(!tiling.left, gpui::Styled::border_l_1)
                .when(!tiling.right, gpui::Styled::border_r_1)
                .when(!tiling.is_tiled(), |inner| {
                    inner.shadow(vec![
                        BoxShadow::new(px(0.), px(0.), hsla(0., 0., 0., 0.4))
                            .blur_radius(SHADOW / 2.),
                    ])
                })
                // Moves over the content aren't the edges'.
                .on_mouse_move(|_, _, cx| cx.stop_propagation())
                .child(content),
        )
        .when(resizable, |frame| frame.child(edge_cursors(tiling)))
        .into_any_element()
}

/**
 * Over the whole window, the resize cursor of the edge or corner under the
 * pointer, so it shows before the press.
 */
fn edge_cursors(tiling: Tiling) -> impl IntoElement {
    canvas(
        |_, window, _| {
            let window_size = window.window_bounds().get_bounds().size;
            window.insert_hitbox(
                Bounds::new(point(px(0.), px(0.)), window_size),
                HitboxBehavior::Normal,
            )
        },
        move |_, hitbox: Hitbox, window, _| {
            let window_size = window.window_bounds().get_bounds().size;
            let Some(edge) = resize_edge(window.mouse_position(), window_size, tiling) else {
                return;
            };
            let cursor = match edge {
                ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
                ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
                ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
                ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
            };
            window.set_cursor_style(cursor, &hitbox);
        },
    )
    .size_full()
    .absolute()
}

/**
 * The edge or corner at `pos` in a window of `window_size`, if any: within
 * the shadow's margin of an edge that isn't tiled, a corner a little
 * further in.
 */
fn resize_edge(
    pos: Point<Pixels>,
    window_size: Size<Pixels>,
    tiling: Tiling,
) -> Option<ResizeEdge> {
    let corner = SHADOW * 1.5;
    if Bounds::new(Point::default(), window_size)
        .inset(corner)
        .contains(&pos)
    {
        return None;
    }
    let (left, top) = (pos.x < corner, pos.y < corner);
    let (right, bottom) = (
        pos.x > window_size.width - corner,
        pos.y > window_size.height - corner,
    );
    let corner_edge = match (top, bottom, left, right) {
        (true, _, true, _) if !tiling.top => Some(ResizeEdge::TopLeft),
        (true, _, _, true) if !tiling.top => Some(ResizeEdge::TopRight),
        (_, true, true, _) if !tiling.bottom => Some(ResizeEdge::BottomLeft),
        (_, true, _, true) if !tiling.bottom => Some(ResizeEdge::BottomRight),
        _ => None,
    };
    corner_edge.or_else(|| {
        if !tiling.top && pos.y < SHADOW {
            Some(ResizeEdge::Top)
        } else if !tiling.bottom && pos.y > window_size.height - SHADOW {
            Some(ResizeEdge::Bottom)
        } else if !tiling.left && pos.x < SHADOW {
            Some(ResizeEdge::Left)
        } else if !tiling.right && pos.x > window_size.width - SHADOW {
            Some(ResizeEdge::Right)
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use gpui::size;

    use super::*;

    #[test]
    fn edges_and_corners_resize_and_the_inside_doesnt() {
        let window = size(px(800.), px(600.));
        let free = Tiling::default();
        let at = |x: f32, y: f32| resize_edge(point(px(x), px(y)), window, free);
        assert_eq!(at(400., 300.), None, "the middle");
        assert_eq!(at(400., 20.), None, "just inside the margin");
        assert_eq!(at(400., 3.), Some(ResizeEdge::Top));
        assert_eq!(at(400., 597.), Some(ResizeEdge::Bottom));
        assert_eq!(at(3., 300.), Some(ResizeEdge::Left));
        assert_eq!(at(797., 300.), Some(ResizeEdge::Right));
        assert_eq!(at(5., 5.), Some(ResizeEdge::TopLeft));
        assert_eq!(at(795., 595.), Some(ResizeEdge::BottomRight));
        // A tiled edge doesn't resize; its corners don't either.
        let tiled = Tiling {
            top: true,
            ..Tiling::default()
        };
        assert_eq!(resize_edge(point(px(400.), px(3.)), window, tiled), None);
        assert_eq!(
            resize_edge(point(px(5.), px(5.)), window, tiled),
            Some(ResizeEdge::Left)
        );
    }
}
