//! Resizable panels: a row or column of panels split by draggable handles.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Axis, ClickEvent, CursorStyle, DragMoveEvent, ElementId, EntityId,
    FocusHandle, IntoElement, KeyBinding, MouseButton, MouseDownEvent, Pixels, Window, actions,
    div, prelude::*, px, relative,
};

use crate::{
    icon::{Icon, IconName},
    theme::{ActiveTheme, Radius},
};

actions!(resizable, [Shrink, Grow]);

const KEY_CONTEXT: &str = "ResizableHandle";

/// The invisible view GPUI wants under the cursor while a handle is dragged.
struct DragGhost;

impl gpui::Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
        gpui::Empty
    }
}

const HANDLE_HIT: Pixels = px(8.);

/// How far one arrow key moves a handle, in percent of the group.
const KEY_STEP: f32 = 5.;

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("left", Shrink, Some(KEY_CONTEXT)),
        KeyBinding::new("up", Shrink, Some(KEY_CONTEXT)),
        KeyBinding::new("right", Grow, Some(KEY_CONTEXT)),
        KeyBinding::new("down", Grow, Some(KEY_CONTEXT)),
    ]);
}

/**
 * One panel of a [`ResizablePanelGroup`]. Sizes are percentages of the
 * group, so panels keep their proportions when the window resizes.
 */
#[derive(IntoElement)]
pub struct ResizablePanel {
    default_size: Option<f32>,
    min_size: f32,
    max_size: f32,
    children: Vec<AnyElement>,
}

impl ResizablePanel {
    /// A panel that shares the space left by panels with a default size.
    #[must_use]
    pub fn new() -> Self {
        Self {
            default_size: None,
            min_size: 0.,
            max_size: 100.,
            children: Vec::new(),
        }
    }

    /**
     * Starting size, in percent of the group (also what a double-click on
     * an adjacent handle restores).
     */
    #[must_use]
    pub fn default_size(mut self, percent: f32) -> Self {
        self.default_size = Some(percent);
        self
    }

    /// Smallest size a drag can reach, in percent (default 0).
    #[must_use]
    pub fn min_size(mut self, percent: f32) -> Self {
        self.min_size = percent;
        self
    }

    /// Largest size a drag can reach, in percent (default 100).
    #[must_use]
    pub fn max_size(mut self, percent: f32) -> Self {
        self.max_size = percent;
        self
    }
}

impl Default for ResizablePanel {
    fn default() -> Self {
        Self::new()
    }
}

impl ParentElement for ResizablePanel {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

// Rendered by the group, which sizes it; standalone it's a plain container.
impl RenderOnce for ResizablePanel {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        div().size_full().children(self.children)
    }
}

type ResizeHandler = Rc<dyn Fn(&[f32], &mut Window, &mut App)>;

/**
 * Panels side by side (`horizontal`) or stacked (`vertical`), with a
 * handle between each pair. Dragging a handle moves space between the two
 * panels next to it, within their min/max sizes; a focused handle moves
 * with the arrow keys, and a double-click puts the pair back to their
 * default sizes. Sizes are kept per `id` while the group is drawn;
 * `on_resize` reports them, and `initial_sizes` gives them back to a group
 * drawn again (after a pane was hidden, say).
 *
 * ```ignore
 * ResizablePanelGroup::horizontal("split")
 *     .with_handle()
 *     .child(ResizablePanel::new().default_size(30.).min_size(15.).child(sidebar))
 *     .child(ResizablePanel::new().child(content))
 * ```
 */
#[derive(IntoElement)]
pub struct ResizablePanelGroup {
    id: ElementId,
    axis: Axis,
    panels: Vec<ResizablePanel>,
    grip: bool,
    on_resize: Option<ResizeHandler>,
    initial: Option<Vec<f32>>,
}

impl ResizablePanelGroup {
    /// Panels laid out left to right.
    #[must_use]
    pub fn horizontal(id: impl Into<ElementId>) -> Self {
        Self::new(id, Axis::Horizontal)
    }

    /// Panels laid out top to bottom.
    #[must_use]
    pub fn vertical(id: impl Into<ElementId>) -> Self {
        Self::new(id, Axis::Vertical)
    }

    fn new(id: impl Into<ElementId>, axis: Axis) -> Self {
        Self {
            id: id.into(),
            axis,
            panels: Vec::new(),
            grip: false,
            on_resize: None,
            initial: None,
        }
    }

    /// Appends a panel.
    #[must_use]
    pub fn child(mut self, panel: ResizablePanel) -> Self {
        self.panels.push(panel);
        self
    }

    /// Appends several panels.
    #[must_use]
    pub fn children(mut self, panels: impl IntoIterator<Item = ResizablePanel>) -> Self {
        self.panels.extend(panels);
        self
    }

    /// Draws a small grip on each handle.
    #[must_use]
    pub fn with_handle(mut self) -> Self {
        self.grip = true;
        self
    }

    /**
     * The sizes (in percent, one per panel) to start from instead of the
     * defaults: those `on_resize` last reported, so a group hidden and
     * shown again keeps them. A double-click still puts the defaults back.
     * Ignored without one size per panel.
     */
    #[must_use]
    pub fn initial_sizes(mut self, sizes: &[f32]) -> Self {
        self.initial = Some(sizes.to_vec());
        self
    }

    /**
     * Called with every panel's size (in percent) after a drag or key
     * press changes them.
     */
    #[must_use]
    pub fn on_resize(mut self, f: impl Fn(&[f32], &mut Window, &mut App) + 'static) -> Self {
        self.on_resize = Some(Rc::new(f));
        self
    }
}

#[derive(Clone, Copy)]
struct Limits {
    min: f32,
    max: f32,
    default: f32,
}

struct GroupState {
    sizes: Vec<f32>,
    /**
     * Handle being dragged: (handle, pointer position along the axis and
     * the pair's sizes at drag start).
     */
    drag: Option<(usize, Pixels, f32, f32)>,
    focus: Vec<FocusHandle>,
}

#[derive(Clone, Copy)]
struct DragHandle {
    group: EntityId,
    handle: usize,
}

fn default_sizes(panels: &[ResizablePanel]) -> Vec<f32> {
    let given: f32 = panels.iter().filter_map(|p| p.default_size).sum();
    let flexible = panels.iter().filter(|p| p.default_size.is_none()).count();
    let share = if flexible == 0 {
        0.
    } else {
        (100. - given).max(0.) / flexible as f32
    };
    let sizes: Vec<f32> = panels
        .iter()
        .map(|p| p.default_size.unwrap_or(share).max(0.))
        .collect();
    let total: f32 = sizes.iter().sum();
    if total <= 0. {
        return vec![100. / panels.len().max(1) as f32; panels.len()];
    }
    sizes.into_iter().map(|s| s * 100. / total).collect()
}

fn clamp_pair(size: f32, pair: f32, a: Limits, b: Limits) -> f32 {
    let lo = a.min.max(pair - b.max);
    let hi = a.max.min(pair - b.min);
    if lo > hi {
        size.clamp(hi, lo)
    } else {
        size.clamp(lo, hi)
    }
}

impl GroupState {
    fn set_pair(&mut self, ix: usize, size: f32, pair: f32, limits: &[Limits]) -> bool {
        let size = clamp_pair(size, pair, limits[ix], limits[ix + 1]);
        if (self.sizes[ix] - size).abs() < f32::EPSILON {
            return false;
        }
        self.sizes[ix] = size;
        self.sizes[ix + 1] = pair - size;
        true
    }

    fn nudge(&mut self, ix: usize, delta: f32, limits: &[Limits]) -> bool {
        let pair = self.sizes[ix] + self.sizes[ix + 1];
        self.set_pair(ix, self.sizes[ix] + delta, pair, limits)
    }
}

fn along(axis: Axis, point: gpui::Point<Pixels>) -> Pixels {
    match axis {
        Axis::Horizontal => point.x,
        Axis::Vertical => point.y,
    }
}

impl RenderOnce for ResizablePanelGroup {
    #[allow(clippy::too_many_lines)] // Panels, handles and the drag listeners.
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let count = self.panels.len();
        let defaults = default_sizes(&self.panels);
        let limits: Rc<[Limits]> = self
            .panels
            .iter()
            .zip(&defaults)
            .map(|(p, &default)| Limits {
                min: p.min_size,
                max: p.max_size,
                default,
            })
            .collect();
        let start = self
            .initial
            .filter(|sizes| sizes.len() == count)
            .unwrap_or_else(|| defaults.clone());
        let state = window.use_keyed_state(self.id.clone(), cx, {
            let sizes = start.clone();
            move |_, _| GroupState {
                sizes,
                drag: None,
                focus: Vec::new(),
            }
        });
        state.update(cx, |s, cx| {
            // Panels were added or removed: start over.
            if s.sizes.len() != count {
                s.sizes.clone_from(&start);
                s.drag = None;
            }
            while s.focus.len() + 1 < count {
                s.focus.push(cx.focus_handle());
            }
        });
        let group = state.entity_id();
        let (sizes, dragging, focus) = {
            let s = state.read(cx);
            (s.sizes.clone(), s.drag.map(|d| d.0), s.focus.clone())
        };
        let axis = self.axis;
        let horizontal = axis == Axis::Horizontal;
        let c = cx.theme().colors;
        let grip_radius = cx.theme().radius(Radius::Sm);
        let on_resize = self.on_resize;

        let report = {
            let state = state.clone();
            let on_resize = on_resize.clone();
            move |window: &mut Window, cx: &mut App| {
                if let Some(f) = &on_resize {
                    let sizes = state.read(cx).sizes.clone();
                    f(&sizes, window, cx);
                }
            }
        };
        let report = Rc::new(report);

        let panels = self.panels.into_iter().enumerate().map(|(ix, panel)| {
            let size = relative(sizes[ix] / 100.);
            div()
                .flex_none()
                .overflow_hidden()
                .map(|this| {
                    if horizontal {
                        this.h_full().w(size)
                    } else {
                        this.w_full().h(size)
                    }
                })
                /*
                 * The divider is the panel's own border, so it never
                 * covers content; the handles only draw over it.
                 */
                .when(ix + 1 < count, |this| {
                    let this = this.border_color(c.border);
                    if horizontal {
                        this.border_r_1()
                    } else {
                        this.border_b_1()
                    }
                })
                .child(panel)
        });

        /*
         * Handles sit over the panels, painted after them so the grab area
         * wins hit-testing on both sides of the line.
         */
        let mut offset = 0.;
        let handles = (0..count.saturating_sub(1)).map(|ix| {
            offset += sizes[ix];
            let at = relative(offset / 100.);
            let focus = focus[ix].clone();
            let active = dragging == Some(ix)
                || (focus.is_focused(window) && window.last_input_was_keyboard());
            let (nudge_state, nudge_limits) = (state.clone(), limits.clone());
            let nudge = {
                let report = report.clone();
                move |delta: f32, window: &mut Window, cx: &mut App| {
                    let changed = nudge_state.update(cx, |s, cx| {
                        let changed = s.nudge(ix, delta, &nudge_limits);
                        if changed {
                            cx.notify();
                        }
                        changed
                    });
                    if changed {
                        report(window, cx);
                    }
                }
            };
            let nudge = Rc::new(nudge);
            let (shrink, grow) = (nudge.clone(), nudge);
            let (down_state, reset_state, reset_limits, reset_report) =
                (state.clone(), state.clone(), limits.clone(), report.clone());

            div()
                .id(ix)
                .debug_selector(move || format!("resizable-handle-{ix}"))
                .key_context(KEY_CONTEXT)
                .track_focus(&focus)
                .absolute()
                .map(|this| {
                    /*
                     * The line is the last 1px of the panel before the
                     * handle; the grab area centers on it.
                     */
                    let back = HANDLE_HIT / 2.;
                    if horizontal {
                        this.top_0()
                            .bottom_0()
                            .left(at)
                            .ml(-back)
                            .w(HANDLE_HIT)
                            .cursor(CursorStyle::ResizeColumn)
                    } else {
                        this.left_0()
                            .right_0()
                            .top(at)
                            .mt(-back)
                            .h(HANDLE_HIT)
                            .cursor(CursorStyle::ResizeRow)
                    }
                })
                .flex()
                .items_center()
                .justify_center()
                .group("resizable-handle")
                .child(
                    div()
                        .absolute()
                        .map(|this| {
                            let start = HANDLE_HIT / 2. - px(1.);
                            if horizontal {
                                this.top_0().bottom_0().left(start).w(px(1.))
                            } else {
                                this.left_0().right_0().top(start).h(px(1.))
                            }
                        })
                        .when(active, |this| this.bg(c.ring))
                        .group_hover("resizable-handle", |s| s.bg(c.ring)),
                )
                .when(self.grip, |this| {
                    this.child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .flex_none()
                            .map(|this| {
                                if horizontal {
                                    this.w(px(12.)).h(px(16.))
                                } else {
                                    this.w(px(16.)).h(px(12.))
                                }
                            })
                            .rounded(grip_radius)
                            .border_1()
                            .border_color(c.border)
                            .bg(c.border)
                            .child(
                                Icon::new(if horizontal {
                                    IconName::GripVertical
                                } else {
                                    IconName::GripHorizontal
                                })
                                .size_px(px(10.))
                                .color(c.foreground),
                            ),
                    )
                })
                .on_action(move |_: &Shrink, window, cx| shrink(-KEY_STEP, window, cx))
                .on_action(move |_: &Grow, window, cx| grow(KEY_STEP, window, cx))
                .on_mouse_down(
                    MouseButton::Left,
                    /*
                     * Not stopped: the drag below starts from this same
                     * mouse-down.
                     */
                    move |event: &MouseDownEvent, _, cx| {
                        down_state.update(cx, |s, cx| {
                            s.drag = Some((
                                ix,
                                along(axis, event.position),
                                s.sizes[ix],
                                s.sizes[ix + 1],
                            ));
                            cx.notify();
                        });
                    },
                )
                .on_click(move |event: &ClickEvent, window, cx| {
                    if event.click_count() == 2 {
                        let changed = reset_state.update(cx, |s, cx| {
                            let pair = s.sizes[ix] + s.sizes[ix + 1];
                            let (a, b) = (reset_limits[ix].default, reset_limits[ix + 1].default);
                            // Keep the pair's total, split as the defaults are.
                            let size = if a + b > 0. {
                                pair * a / (a + b)
                            } else {
                                pair / 2.
                            };
                            let changed = s.set_pair(ix, size, pair, &reset_limits);
                            cx.notify();
                            changed
                        });
                        if changed {
                            reset_report(window, cx);
                        }
                    }
                })
                .on_drag(DragHandle { group, handle: ix }, |_, _, _, cx| {
                    cx.new(|_| DragGhost)
                })
        });
        let handles: Vec<_> = handles.collect();

        let (move_state, up_state, out_state) = (state.clone(), state.clone(), state);
        div()
            .id(self.id)
            .relative()
            .flex()
            .when(!horizontal, Styled::flex_col)
            .size_full()
            .overflow_hidden()
            .children(panels)
            .children(handles)
            .on_drag_move(move |event: &DragMoveEvent<DragHandle>, window, cx| {
                let drag = *event.drag(cx);
                if drag.group != group {
                    return;
                }
                let length = match axis {
                    Axis::Horizontal => event.bounds.size.width,
                    Axis::Vertical => event.bounds.size.height,
                };
                if length <= px(0.) {
                    return;
                }
                let changed = move_state.update(cx, |s, cx| {
                    let Some((ix, start, a, b)) = s.drag else {
                        return false;
                    };
                    if ix != drag.handle {
                        return false;
                    }
                    let delta = (along(axis, event.event.position) - start) / length * 100.;
                    let changed = s.set_pair(ix, a + delta, a + b, &limits);
                    if changed {
                        cx.notify();
                    }
                    changed
                });
                if changed {
                    report(window, cx);
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_state.update(cx, |s, cx| {
                    if s.drag.take().is_some() {
                        cx.notify();
                    }
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                out_state.update(cx, |s, cx| {
                    if s.drag.take().is_some() {
                        cx.notify();
                    }
                });
            })
    }
}

#[cfg(test)]
mod tests {
    use gpui::{Modifiers, TestAppContext, point};

    use super::*;

    fn limits(min: f32, max: f32) -> Limits {
        Limits {
            min,
            max,
            default: 50.,
        }
    }

    #[test]
    fn defaults_share_the_rest_and_add_up() {
        let sizes = default_sizes(&[
            ResizablePanel::new().default_size(20.),
            ResizablePanel::new(),
            ResizablePanel::new(),
        ]);
        assert_eq!(sizes, vec![20., 40., 40.]);
        let sizes = default_sizes(&[
            ResizablePanel::new().default_size(30.),
            ResizablePanel::new().default_size(30.),
        ]);
        assert_eq!(sizes, vec![50., 50.]);
    }

    #[test]
    fn pairs_stay_within_both_limits() {
        let (a, b) = (limits(10., 70.), limits(20., 100.));
        // Panel a can't pass 70; b can't drop under 20, so a stops at 60.
        for (size, want) in [(90., 60.), (0., 10.), (40., 40.)] {
            assert!((clamp_pair(size, 80., a, b) - want).abs() < f32::EPSILON);
        }
    }

    struct Split;

    impl Render for Split {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().size_full().child(
                ResizablePanelGroup::horizontal("split")
                    .child(ResizablePanel::new().default_size(25.).min_size(10.))
                    .child(ResizablePanel::new())
                    .child(ResizablePanel::new().min_size(20.)),
            )
        }
    }

    fn handle_x(cx: &mut gpui::VisualTestContext, ix: usize) -> Pixels {
        let selector = ["resizable-handle-0", "resizable-handle-1"][ix];
        cx.debug_bounds(selector)
            .expect("handle rendered")
            .center()
            .x
    }

    #[gpui::test]
    fn dragging_a_handle_moves_space_between_neighbors(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, _| Split);
        cx.run_until_parked();
        let first = handle_x(cx, 0);
        let second = handle_x(cx, 1);

        let start = cx.debug_bounds("resizable-handle-0").unwrap().center();
        let (button, none) = (MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_down(start, button, none);
        for dx in [20., 60., 100.] {
            cx.simulate_mouse_move(start + point(px(dx), px(0.)), button, none);
        }
        cx.simulate_mouse_up(start + point(px(100.), px(0.)), button, none);
        cx.run_until_parked();
        let moved = handle_x(cx, 0);
        assert!(
            (moved - first - px(100.)).abs() < px(1.),
            "handle follows the pointer ({first:?} -> {moved:?})"
        );
        assert_eq!(handle_x(cx, 1), second, "the other handle stays put");

        let start = cx.debug_bounds("resizable-handle-0").unwrap().center();
        cx.simulate_mouse_down(start, button, none);
        // The first move starts the drag; the next one moves it.
        cx.simulate_mouse_move(start - point(px(10.), px(0.)), button, none);
        cx.simulate_mouse_move(point(px(-500.), start.y), button, none);
        cx.simulate_mouse_up(point(px(-500.), start.y), button, none);
        cx.run_until_parked();
        let min = handle_x(cx, 0);
        let total = second / 0.625; // The second handle sits at 25% + 37.5%.
        assert!(
            (min - total * 0.1).abs() < px(2.),
            "clamped to the minimum: {min:?} of {total:?}"
        );
    }

    #[gpui::test]
    fn arrow_keys_move_a_focused_handle(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, _| Split);
        cx.run_until_parked();
        let before = handle_x(cx, 1);
        let start = cx.debug_bounds("resizable-handle-1").unwrap().center();
        cx.simulate_click(start, Modifiers::default());
        cx.simulate_keystrokes("left left");
        cx.run_until_parked();
        let left = handle_x(cx, 1);
        assert!(left < before, "moved left: {before:?} -> {left:?}");
        cx.simulate_keystrokes("right right right right right right right right right");
        cx.run_until_parked();
        let right = handle_x(cx, 1);
        // The last panel keeps its 20% minimum.
        let total = before / 0.625;
        assert!(
            (right - total * 0.8).abs() < px(2.),
            "clamped by the next panel's minimum"
        );
    }

    struct Restored;

    impl Render for Restored {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            div().size_full().child(
                ResizablePanelGroup::horizontal("restored")
                    .initial_sizes(&[50., 50.])
                    .child(ResizablePanel::new().default_size(25.))
                    .child(ResizablePanel::new().default_size(75.)),
            )
        }
    }

    #[gpui::test]
    fn initial_sizes_start_the_group_and_a_double_click_resets_to_defaults(
        cx: &mut TestAppContext,
    ) {
        cx.update(crate::init);
        let (_, cx) = cx.add_window_view(|_, _| Restored);
        cx.run_until_parked();
        let total = cx.debug_bounds("resizable-handle-0").unwrap();
        let width = cx.update(|window, _| window.viewport_size().width);
        assert!(
            (total.center().x - width * 0.5).abs() < px(2.),
            "starts at 50%"
        );

        let at = total.center();
        cx.simulate_event(gpui::MouseDownEvent {
            position: at,
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 2,
            first_mouse: false,
        });
        cx.simulate_event(gpui::MouseUpEvent {
            position: at,
            button: MouseButton::Left,
            modifiers: Modifiers::default(),
            click_count: 2,
        });
        cx.run_until_parked();
        let reset = handle_x(cx, 0);
        assert!(
            (reset - width * 0.25).abs() < px(2.),
            "back to the default 25%"
        );
    }
}
