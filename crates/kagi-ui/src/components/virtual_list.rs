/*!
 * Virtual lists: render only the visible rows of a long list.
 * [`VirtualList`] needs rows of one height; [`VariableList`] measures each.
 */

use std::ops::Range;

use gpui::{
    AnyElement, App, Div, ElementId, FollowMode, InteractiveElement, IntoElement, List,
    ListAlignment, ListHorizontalSizingBehavior, ListOffset, ListState, ParentElement, Pixels,
    Point, ScrollStrategy, StyleRefinement, Styled, UniformList, UniformListScrollHandle, Window,
    div, list, px, uniform_list,
};

use crate::styled::contain_wheel;

/**
 * Scrolls a [`VirtualList`] from code (e.g. to follow a keyboard
 * selection). Cheap to clone; clones share the same list.
 */
#[derive(Clone, Default)]
pub struct VirtualListScrollHandle(UniformListScrollHandle);

impl VirtualListScrollHandle {
    /// Creates a handle; attach it with [`VirtualList::track_scroll`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Scrolls the least amount needed to show item `ix`.
    pub fn scroll_to_item(&self, ix: usize) {
        self.0.scroll_to_item(ix, ScrollStrategy::Nearest);
    }

    /// Scrolls so item `ix` is at the top.
    pub fn scroll_to_item_top(&self, ix: usize) {
        self.0.scroll_to_item(ix, ScrollStrategy::Top);
    }

    /**
     * The vertical scroll offset: 0 at the top, negative once scrolled. Kept
     * within the list, as the wheel moves it past the ends until layout puts
     * it back, and a render can land in between.
     */
    pub(crate) fn offset_y(&self) -> Pixels {
        let list = self.0.0.borrow();
        // Not negated: that gives a list with nothing to scroll -0, which orders under 0.
        let end = px(0.) - list.base_handle.max_offset().y;
        list.base_handle.offset().y.max(end).min(px(0.))
    }

    /// Puts the list back at an offset read with [`Self::offset_y`].
    pub(crate) fn set_offset_y(&self, y: Pixels) {
        let list = self.0.0.borrow();
        let mut offset = list.base_handle.offset();
        offset.y = y;
        list.base_handle.set_offset(offset);
    }

    /// How far the list can scroll each way.
    pub(crate) fn max_offset(&self) -> Point<Pixels> {
        self.0.0.borrow().base_handle.max_offset()
    }

    /// Whether the list is scrolled all the way up; one too short to scroll always is.
    pub(crate) fn is_at_top(&self) -> bool {
        self.offset_y() >= px(0.)
    }
}

/**
 * A vertically scrolling list that only renders the rows in view, so it
 * stays fast with hundreds of thousands of items. Every row must have the
 * same height (the first row is measured); use [`VariableList`] when they
 * differ. Give rows `w_full()` so they
 * span the list's width.
 *
 * The list fills the height its parent gives it; put it in a container
 * with a bounded height. `render` receives the range of visible indices.
 *
 * ```ignore
 * VirtualList::new("files", files.len(), move |range, _, _| {
 *     range.map(|ix| div().w_full().h(px(28.)).child(files[ix].clone()).into_any_element()).collect()
 * })
 * .track_scroll(&self.scroll_handle)
 * ```
 *
 * Inside a view, use `cx.processor` so the closure can read the view:
 * `VirtualList::new("rows", n, cx.processor(|this, range, window, cx| ...))`.
 */
pub struct VirtualList {
    list: UniformList,
    handle: VirtualListScrollHandle,
    lets_wheel_out: bool,
}

impl VirtualList {
    /// Creates a list of `count` items.
    #[must_use]
    pub fn new(
        id: impl Into<ElementId>,
        count: usize,
        render: impl 'static + Fn(Range<usize>, &mut Window, &mut App) -> Vec<AnyElement>,
    ) -> Self {
        Self {
            list: uniform_list(id, count, render).flex_1().min_h_0(),
            handle: VirtualListScrollHandle::new(),
            lets_wheel_out: false,
        }
    }

    /// Leaves it to the container around the list to stop the wheel's events.
    pub(crate) fn let_wheel_out(mut self) -> Self {
        self.lets_wheel_out = true;
        self
    }

    /**
     * Scrolls sideways too, as wide as item `widest` (the list measures
     * one item for its width, so name the widest): for rows that don't
     * wrap, such as long lines of text.
     */
    #[must_use]
    pub fn horizontal_scroll(mut self, widest: usize) -> Self {
        self.list = self
            .list
            .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
            .with_width_from_item(Some(widest));
        self
    }

    /// Connects a scroll handle.
    #[must_use]
    pub fn track_scroll(mut self, handle: &VirtualListScrollHandle) -> Self {
        self.handle = handle.clone();
        self
    }
}

impl Styled for VirtualList {
    fn style(&mut self) -> &mut StyleRefinement {
        self.list.style()
    }
}

impl IntoElement for VirtualList {
    type Element = UniformList;

    fn into_element(self) -> Self::Element {
        let handle = self.handle;
        let list = self.list.track_scroll(&handle.0);
        if self.lets_wheel_out {
            return list;
        }
        list.on_scroll_wheel(move |event, window, cx| {
            contain_wheel(event, handle.max_offset(), window, cx);
        })
    }
}

/**
 * How far past the viewport a [`VariableList`] renders and measures rows,
 * so scrolling doesn't show them popping in.
 */
const OVERDRAW: Pixels = px(200.);

/**
 * The state of a [`VariableList`]: its item count, measured row heights
 * and scroll position. Keep it in your view (it is cheap to clone; clones
 * share the same list) and tell it when the items change.
 */
#[derive(Clone)]
pub struct VariableListState(ListState);

impl VariableListState {
    /// State for `count` items, scrolled to the top.
    #[must_use]
    pub fn new(count: usize) -> Self {
        Self(ListState::new(count, ListAlignment::Top, OVERDRAW))
    }

    /**
     * State for `count` items that sticks to the bottom, like a chat log
     * or a terminal: it starts scrolled to the end, and short lists sit at
     * the bottom.
     */
    #[must_use]
    pub fn bottom_aligned(count: usize) -> Self {
        Self(ListState::new(count, ListAlignment::Bottom, OVERDRAW))
    }

    /// Number of items.
    #[must_use]
    pub fn item_count(&self) -> usize {
        self.0.item_count()
    }

    /**
     * Replaces every item with `count` new ones, forgetting all heights
     * and the scroll position.
     */
    pub fn reset(&self, count: usize) {
        self.0.reset(count);
    }

    /**
     * Replaces the items in `old` with `count` new ones (insert with an
     * empty range, remove with `count` 0). Other rows keep their heights
     * and the scroll position is kept.
     */
    pub fn splice(&self, old: Range<usize>, count: usize) {
        self.0.splice(old, count);
    }

    /**
     * Measures the items in `range` again, when their content changed
     * height without being replaced (text streaming in, a row expanded).
     */
    pub fn remeasure_items(&self, range: Range<usize>) {
        self.0.remeasure_items(range);
    }

    /**
     * Measures every item again (e.g. after the font size changed),
     * keeping the scroll position in proportion.
     */
    pub fn remeasure(&self) {
        self.0.remeasure();
    }

    /// Scrolls the least amount needed to show item `ix`.
    pub fn scroll_to_item(&self, ix: usize) {
        self.0.scroll_to_reveal_item(ix);
    }

    /// Scrolls so item `ix` is at the top.
    pub fn scroll_to_item_top(&self, ix: usize) {
        self.0.scroll_to(ListOffset {
            item_ix: ix,
            offset_in_item: px(0.),
        });
    }

    /**
     * Scrolls by `distance`, down when positive. Keep it under a view's
     * height: rows further off may not be measured yet.
     */
    pub fn scroll_by(&self, distance: Pixels) {
        self.0.scroll_by(distance);
    }

    /// Scrolls to the end of the list.
    pub fn scroll_to_end(&self) {
        self.0.scroll_to_end();
    }

    /**
     * Keeps the list at its end as items are added, until the user scrolls
     * up; it follows again once they scroll back to the bottom. Meant for
     * [`Self::bottom_aligned`] lists.
     */
    pub fn follow_tail(&self) {
        self.0.set_follow_mode(FollowMode::Tail);
    }

    /**
     * Stops following the end at the current position; scrolling back to
     * the bottom (or [`Self::follow_tail`]) resumes it.
     */
    pub fn pause_tail(&self) {
        self.0.pause_following_tail();
    }

    /// Whether the list is following the end now.
    #[must_use]
    pub fn is_following_tail(&self) -> bool {
        self.0.is_following_tail()
    }

    /**
     * Where the list is scrolled, to put it back with [`Self::set_top`]
     * after a [`Self::reset`].
     */
    pub(crate) fn top(&self) -> ListOffset {
        self.0.logical_scroll_top()
    }

    /// Scrolls back to `top`, read with [`Self::top`]; past the end, to it.
    pub(crate) fn set_top(&self, top: ListOffset) {
        self.0.scroll_to(top);
    }

    /// The first item at least partly in view.
    #[must_use]
    pub fn first_visible_item(&self) -> usize {
        self.0.logical_scroll_top().item_ix
    }
}

/**
 * A vertically scrolling list whose rows may each have a different height.
 * Only rows in view (plus a margin) are rendered, and each is measured the
 * first time it is, so long lists of wrapped text, cards or messages stay
 * fast. Give rows `w_full()` so they span the list's width.
 *
 * Unlike [`VirtualList`], the state lives outside the element: create a
 * [`VariableListState`] once, keep it in the view, and call
 * [`VariableListState::splice`] or [`VariableListState::reset`] when
 * items are added or removed. `render` is called with one item index.
 *
 * ```ignore
 * // In the view's constructor:
 * let state = VariableListState::new(messages.len());
 * // In render:
 * VariableList::new(&self.state, cx.processor(|this, ix, _, _| {
 *     div().w_full().p_2().child(this.messages[ix].clone()).into_any_element()
 * }))
 * ```
 */
pub struct VariableList {
    list: List,
    state: ListState,
}

impl VariableList {
    /// Creates a list over `state`'s items.
    #[must_use]
    pub fn new(
        state: &VariableListState,
        render: impl 'static + FnMut(usize, &mut Window, &mut App) -> AnyElement,
    ) -> Self {
        Self {
            list: list(state.0.clone(), render).flex_1().min_h_0(),
            state: state.0.clone(),
        }
    }
}

impl Styled for VariableList {
    fn style(&mut self) -> &mut StyleRefinement {
        self.list.style()
    }
}

impl IntoElement for VariableList {
    type Element = Div;

    fn into_element(self) -> Self::Element {
        /*
         * `List` takes no listeners of its own, so a wrapper keeps the wheel
         * (see `contain_wheel`). It takes the list's layout style, and the
         * list fills it.
         */
        let state = self.state;
        let mut list = self.list;
        let mut wrapper = div().flex().flex_col();
        *wrapper.style() = std::mem::take(list.style());
        wrapper
            .child(list.size_full())
            .on_scroll_wheel(move |event, window, cx| {
                contain_wheel(event, state.max_offset_for_scrollbar(), window, cx);
            })
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Context, Render, TestAppContext, div, px};

    use super::*;

    struct Big {
        rendered: Rc<RefCell<Vec<usize>>>,
        handle: VirtualListScrollHandle,
    }

    impl Render for Big {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rendered = self.rendered.clone();
            div().size_full().flex().flex_col().child(
                VirtualList::new("big", 100_000, move |range, _, _| {
                    rendered.borrow_mut().extend(range.clone());
                    range
                        .map(|ix| div().h(px(20.)).child(ix.to_string()).into_any_element())
                        .collect()
                })
                .track_scroll(&self.handle),
            )
        }
    }

    #[gpui::test]
    fn renders_only_visible_rows(cx: &mut TestAppContext) {
        let rendered = Rc::new(RefCell::new(Vec::new()));
        let handle = VirtualListScrollHandle::new();
        let (_, cx) = cx.add_window_view(|_, _| Big {
            rendered: rendered.clone(),
            handle: handle.clone(),
        });
        cx.run_until_parked();
        let count = rendered.borrow().len();
        assert!(count > 0 && count < 500, "rendered {count} rows");

        rendered.borrow_mut().clear();
        handle.scroll_to_item_top(50_000);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        let rendered = rendered.borrow();
        assert!(rendered.contains(&50_000));
        // Row 0 is always rendered once to measure the row height.
        assert!(!rendered.contains(&100), "rows above the view are skipped");
    }
}

#[cfg(test)]
mod variable_tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Context, Render, TestAppContext, div, px, size};

    use super::*;

    fn height(ix: usize) -> Pixels {
        if ix.is_multiple_of(10) {
            px(200.)
        } else {
            px(20.)
        }
    }

    struct Mixed {
        rendered: Rc<RefCell<Vec<usize>>>,
        state: VariableListState,
    }

    impl Render for Mixed {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let rendered = self.rendered.clone();
            div().size_full().flex().flex_col().child(VariableList::new(
                &self.state,
                move |ix, _, _| {
                    rendered.borrow_mut().push(ix);
                    div()
                        .debug_selector(move || format!("row-{ix}"))
                        .w_full()
                        .h(height(ix))
                        .child(ix.to_string())
                        .into_any_element()
                },
            ))
        }
    }

    fn setup(
        count: usize,
        cx: &mut TestAppContext,
    ) -> (
        VariableListState,
        Rc<RefCell<Vec<usize>>>,
        &mut gpui::VisualTestContext,
    ) {
        let rendered = Rc::new(RefCell::new(Vec::new()));
        let state = VariableListState::new(count);
        let (view_rendered, view_state) = (rendered.clone(), state.clone());
        let (_, cx) = cx.add_window_view(|_, _| Mixed {
            rendered: view_rendered,
            state: view_state,
        });
        cx.simulate_resize(size(px(400.), px(600.)));
        cx.run_until_parked();
        (state, rendered, cx)
    }

    #[gpui::test]
    fn rows_keep_their_own_heights(cx: &mut TestAppContext) {
        let (_, _, cx) = setup(1000, cx);
        let bounds = |selector: &'static str, cx: &mut gpui::VisualTestContext| {
            cx.debug_bounds(selector).expect("row rendered")
        };
        assert_eq!(bounds("row-0", cx).size.height, px(200.));
        assert_eq!(bounds("row-1", cx).size.height, px(20.));
        assert_eq!(bounds("row-1", cx).origin.y, bounds("row-0", cx).bottom());
        assert_eq!(bounds("row-10", cx).size.height, px(200.));
    }

    #[gpui::test]
    fn renders_only_rows_near_the_view(cx: &mut TestAppContext) {
        let (state, rendered, cx) = setup(100_000, cx);
        let max = rendered.borrow().iter().copied().max().unwrap();
        assert!(max < 200, "rendered up to row {max}");

        rendered.borrow_mut().clear();
        state.scroll_to_item_top(50_000);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert_eq!(state.first_visible_item(), 50_000);
        let rendered = rendered.borrow();
        assert!(rendered.contains(&50_000));
        assert!(!rendered.contains(&100), "rows far above are skipped");
    }

    #[gpui::test]
    fn splice_adds_rows(cx: &mut TestAppContext) {
        let (state, rendered, cx) = setup(3, cx);
        rendered.borrow_mut().clear();
        state.splice(3..3, 2);
        assert_eq!(state.item_count(), 5);
        cx.update(|window, _| window.refresh());
        cx.run_until_parked();
        assert!(rendered.borrow().contains(&4));
    }
}

#[cfg(test)]
mod contain_tests {
    use gpui::{
        Context, Render, ScrollDelta, ScrollHandle, ScrollWheelEvent, TestAppContext, div, point,
        prelude::*, px,
    };

    use super::*;
    use crate::styled::ScrollContainExt;

    #[derive(Clone, Copy)]
    enum Inner {
        Virtual,
        Variable,
        Div,
    }

    struct Page {
        inner: Inner,
        rows: usize,
        outer: ScrollHandle,
        list: VirtualListScrollHandle,
        variable: VariableListState,
        div: ScrollHandle,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let row = |ix: usize| div().h(px(20.)).child(ix.to_string()).into_any_element();
            let inner = match self.inner {
                Inner::Virtual => VirtualList::new("rows", self.rows, move |range, _, _| {
                    range.map(row).collect()
                })
                .track_scroll(&self.list)
                .into_any_element(),
                Inner::Variable => {
                    VariableList::new(&self.variable, move |ix, _, _| row(ix)).into_any_element()
                }
                Inner::Div => div()
                    .id("rows")
                    .size_full()
                    .overflow_y_scroll()
                    .contain_scroll(&self.div)
                    .children((0..self.rows).map(row))
                    .into_any_element(),
            };
            div()
                .id("page")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.outer)
                .child(div().flex().flex_col().h(px(300.)).child(inner))
                .child(div().h(px(3000.)))
        }
    }

    /**
     * Wheels 100px down over the inner list; returns how far the page and
     * the inner list moved.
     */
    fn wheel(inner: Inner, rows: usize, cx: &mut TestAppContext) -> (Pixels, Pixels) {
        let page = ScrollHandle::new();
        let list = VirtualListScrollHandle::new();
        let variable = VariableListState::new(rows);
        let div = ScrollHandle::new();
        let (_, cx) = cx.add_window_view(|_, _| Page {
            inner,
            rows,
            outer: page.clone(),
            list: list.clone(),
            variable: variable.clone(),
            div: div.clone(),
        });
        cx.run_until_parked();
        cx.simulate_event(ScrollWheelEvent {
            position: point(px(50.), px(100.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(-100.))),
            ..Default::default()
        });
        cx.run_until_parked();
        let inner_moved = match inner {
            Inner::Virtual => -list.0.0.borrow().base_handle.offset().y,
            Inner::Variable => -variable.0.scroll_px_offset_for_scrollbar().y,
            Inner::Div => -div.offset().y,
        };
        (-page.offset().y, inner_moved)
    }

    #[gpui::test]
    fn inner_lists_keep_the_wheel(cx: &mut TestAppContext) {
        for inner in [Inner::Virtual, Inner::Variable, Inner::Div] {
            let (page, list) = wheel(inner, 100, cx);
            assert_eq!(page, px(0.), "the page stays put");
            assert_eq!(list, px(100.), "the list scrolls");
        }
    }

    #[gpui::test]
    fn lists_that_fit_pass_the_wheel_on(cx: &mut TestAppContext) {
        for inner in [Inner::Virtual, Inner::Variable, Inner::Div] {
            let (page, _) = wheel(inner, 3, cx);
            assert_eq!(page, px(100.), "the page scrolls");
        }
    }
}
