//! Pagination.

use std::rc::Rc;

use gpui::{App, Div, ElementId, IntoElement, SharedString, Window, div, prelude::*};

use super::{Button, ButtonVariant, checkbox::ChangeHandler};
use crate::{
    icon::{Icon, IconName},
    styled::{DISABLED_OPACITY, Disableable, Sizable},
    theme::{ActiveTheme, Size},
};

/**
 * One slot of a page row: a page number, or a gap standing for the pages
 * left out.
 */
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageItem {
    /// A page, counted from 1.
    Page(usize),
    /// Pages left out.
    Ellipsis,
}

/**
 * The page row for `current` of `total` pages (both counted from 1):
 * `boundaries` pages at each end, `siblings` on each side of the current
 * one, and an [`PageItem::Ellipsis`] for each gap.
 *
 * The row always has the same number of slots
 * (`2 * boundaries + 2 * siblings + 3`, or `total` when fewer), so the
 * buttons don't shift as the page changes. A gap never stands for a single
 * page: that page is shown instead.
 */
#[must_use]
pub fn page_items(
    total: usize,
    current: usize,
    siblings: usize,
    boundaries: usize,
) -> Vec<PageItem> {
    let slots = 2 * boundaries + 2 * siblings + 3;
    if total <= slots {
        return (1..=total).map(PageItem::Page).collect();
    }
    let current = current.clamp(1, total);
    let pages = |range: std::ops::RangeInclusive<usize>| range.map(PageItem::Page);
    /*
     * Pages at the start (or end) when the current page is close enough that
     * the run around it would touch the boundary pages.
     */
    let run = slots - 1 - boundaries;
    let mut items = Vec::with_capacity(slots);
    if current <= boundaries + siblings + 2 {
        items.extend(pages(1..=run));
        items.push(PageItem::Ellipsis);
        items.extend(pages(total - boundaries + 1..=total));
    } else if current + boundaries + siblings + 1 >= total {
        items.extend(pages(1..=boundaries));
        items.push(PageItem::Ellipsis);
        items.extend(pages(total - run + 1..=total));
    } else {
        items.extend(pages(1..=boundaries));
        items.push(PageItem::Ellipsis);
        items.extend(pages(current - siblings..=current + siblings));
        items.push(PageItem::Ellipsis);
        items.extend(pages(total - boundaries + 1..=total));
    }
    items
}

/**
 * Previous / numbered pages / next. Controlled: the caller owns the page
 * (counted from 1) and updates it in [`Pagination::on_change`].
 *
 * ```ignore
 * Pagination::new("pages")
 *     .total_pages(20)
 *     .page(self.page)
 *     .on_change(cx.listener(|this, page, _, cx| { this.page = *page; cx.notify(); }))
 * ```
 */
#[derive(IntoElement)]
#[allow(clippy::struct_excessive_bools)] // Independent display options.
pub struct Pagination {
    id: ElementId,
    page: usize,
    total: usize,
    /// Set when the number of pages isn't known: whether a next page exists.
    has_next: Option<bool>,
    siblings: usize,
    boundaries: usize,
    size: Size,
    disabled: bool,
    compact: bool,
    edges: bool,
    labels: bool,
    previous_label: SharedString,
    next_label: SharedString,
    on_change: Option<ChangeHandler<usize>>,
}

impl Pagination {
    /**
     * Creates a pagination on page 1 of 1. `id` must be unique among
     * siblings.
     */
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            page: 1,
            total: 1,
            has_next: None,
            siblings: 1,
            boundaries: 1,
            size: Size::default(),
            disabled: false,
            compact: false,
            edges: false,
            labels: true,
            previous_label: "Previous".into(),
            next_label: "Next".into(),
            on_change: None,
        }
    }

    /// The current page, counted from 1.
    #[must_use]
    pub fn page(mut self, page: usize) -> Self {
        self.page = page;
        self
    }

    /// The number of pages (at least 1 is shown).
    #[must_use]
    pub fn total_pages(mut self, total: usize) -> Self {
        self.total = total;
        self
    }

    /**
     * For when the number of pages isn't known (yet), e.g. while a
     * database counts the rows: shows the current page alone, Next goes on
     * while `has_next`, and there is no Last button. Overrides
     * [`Self::total_pages`].
     */
    #[must_use]
    pub fn has_next(mut self, has_next: bool) -> Self {
        self.has_next = Some(has_next);
        self
    }

    /// Pages shown on each side of the current one (default 1).
    #[must_use]
    pub fn siblings(mut self, siblings: usize) -> Self {
        self.siblings = siblings;
        self
    }

    /// Pages always shown at each end (default 1; 0 hides them).
    #[must_use]
    pub fn boundaries(mut self, boundaries: usize) -> Self {
        self.boundaries = boundaries;
        self
    }

    /// Shows `page / total` between the arrows instead of page buttons.
    #[must_use]
    pub fn compact(mut self) -> Self {
        self.compact = true;
        self
    }

    /// Adds first and last page buttons.
    #[must_use]
    pub fn edges(mut self, edges: bool) -> Self {
        self.edges = edges;
        self
    }

    /**
     * Shows the previous/next labels next to their arrows (on by default);
     * without them the arrows get tooltips.
     */
    #[must_use]
    pub fn labels(mut self, labels: bool) -> Self {
        self.labels = labels;
        self
    }

    /// Replaces the "Previous" and "Next" labels (and tooltips).
    #[must_use]
    pub fn label_text(
        mut self,
        previous: impl Into<SharedString>,
        next: impl Into<SharedString>,
    ) -> Self {
        self.previous_label = previous.into();
        self.next_label = next.into();
        self
    }

    /**
     * Called with the new page when a button is clicked (or pressed with
     * Enter or Space). Never called with the current page.
     */
    #[must_use]
    pub fn on_change(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl Sizable for Pagination {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl Disableable for Pagination {
    fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

fn inert_slot(size: Size, disabled: bool, cx: &App) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(size.control_height())
        .min_w(size.control_height())
        .text_color(cx.theme().colors.muted_foreground)
        .when(disabled, |this| this.opacity(DISABLED_OPACITY))
}

impl RenderOnce for Pagination {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let known = self.has_next.is_none();
        let total = match self.has_next {
            Some(has_next) => self.page.max(1) + usize::from(has_next),
            None => self.total.max(1),
        };
        let page = self.page.clamp(1, total);
        let size = self.size;
        let on_change = self.on_change.clone();
        let disabled = self.disabled;
        let go = move |button: Button, target: usize| {
            let on_change = on_change.clone();
            button
                .with_size(size)
                .disabled(disabled || target == page)
                .when(!disabled && target != page, |this| {
                    this.on_click(move |_, window, cx| {
                        if let Some(on_change) = &on_change {
                            on_change(&target, window, cx);
                        }
                    })
                })
        };
        let arrow = |id: &'static str, icon: IconName, label: &SharedString, target: usize| {
            let button = Button::new(id).icon(icon).ghost();
            let button = if self.labels {
                button
                    .label(label.clone())
                    .when(id == "next", Button::icon_end)
            } else {
                button.tooltip(label.clone())
            };
            div()
                .debug_selector(move || format!("pagination-{id}"))
                .child(go(button, target))
        };

        let items = if self.compact || !known {
            let count = if known {
                format!("{page} / {total}")
            } else {
                page.to_string()
            };
            vec![
                inert_slot(size, disabled, cx)
                    .px(size.padding_x())
                    .whitespace_nowrap()
                    .debug_selector(|| "pagination-count".into())
                    .child(count)
                    .into_any_element(),
            ]
        } else {
            page_items(total, page, self.siblings, self.boundaries)
                .into_iter()
                .map(|item| match item {
                    PageItem::Page(n) => {
                        let button = Button::new(ElementId::Integer(n as u64))
                            .label(n.to_string())
                            .min_square()
                            .variant(if n == page {
                                ButtonVariant::Outline
                            } else {
                                ButtonVariant::Ghost
                            });
                        // The current page isn't dimmed, only inert.
                        let button = go(button, n).disabled(disabled);
                        div()
                            .debug_selector(move || format!("pagination-page-{n}"))
                            .child(button)
                            .into_any_element()
                    }
                    PageItem::Ellipsis => inert_slot(size, disabled, cx)
                        .child(Icon::new(IconName::Ellipsis).with_size(size))
                        .into_any_element(),
                })
                .collect()
        };

        let edge = |id: &'static str, icon: IconName, tooltip: &'static str, target: usize| {
            (self.edges && (known || id == "first"))
                .then(|| go(Button::new(id).icon(icon).ghost().tooltip(tooltip), target))
        };

        div()
            .id(self.id.clone())
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .text_size(size.text_size())
            .children(edge("first", IconName::ChevronsLeft, "First page", 1))
            .child(arrow(
                "previous",
                IconName::ChevronLeft,
                &self.previous_label,
                page.saturating_sub(1).max(1),
            ))
            .children(items)
            .child(arrow(
                "next",
                IconName::ChevronRight,
                &self.next_label,
                (page + 1).min(total),
            ))
            .children(edge("last", IconName::ChevronsRight, "Last page", total))
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Context, Modifiers, Render, TestAppContext, Window, div};

    use super::*;
    use PageItem::{Ellipsis as E, Page as P};

    #[test]
    fn short_rows_show_every_page() {
        assert_eq!(page_items(0, 1, 1, 1), vec![]);
        assert_eq!(page_items(3, 2, 1, 1), vec![P(1), P(2), P(3)]);
        assert_eq!(page_items(7, 4, 1, 1).len(), 7);
    }

    #[test]
    fn long_rows_keep_their_width() {
        let row = |current| page_items(10, current, 1, 1);
        assert_eq!(row(1), vec![P(1), P(2), P(3), P(4), P(5), E, P(10)]);
        assert_eq!(row(4), vec![P(1), P(2), P(3), P(4), P(5), E, P(10)]);
        assert_eq!(row(5), vec![P(1), E, P(4), P(5), P(6), E, P(10)]);
        assert_eq!(row(6), vec![P(1), E, P(5), P(6), P(7), E, P(10)]);
        assert_eq!(row(7), vec![P(1), E, P(6), P(7), P(8), P(9), P(10)]);
        assert_eq!(row(10), vec![P(1), E, P(6), P(7), P(8), P(9), P(10)]);
        assert_eq!(row(99), row(10));
        for current in 1..=10 {
            assert_eq!(row(current).len(), 7);
        }
    }

    #[test]
    fn siblings_and_boundaries() {
        assert_eq!(
            page_items(20, 10, 2, 2),
            vec![
                P(1),
                P(2),
                E,
                P(8),
                P(9),
                P(10),
                P(11),
                P(12),
                E,
                P(19),
                P(20)
            ]
        );
        assert_eq!(page_items(20, 10, 1, 0), vec![E, P(9), P(10), P(11), E]);
        assert_eq!(page_items(20, 1, 0, 0), vec![P(1), P(2), E]);
    }

    struct Open {
        page: usize,
        has_next: bool,
    }

    impl Render for Open {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().child(
                Pagination::new("open")
                    .compact()
                    .edges(true)
                    .page(self.page)
                    .has_next(self.has_next)
                    .on_change(cx.listener(|this, page: &usize, _, cx| {
                        this.page = *page;
                        this.has_next = *page < 3;
                        cx.notify();
                    })),
            )
        }
    }

    #[gpui::test]
    fn an_unknown_total_pages_on_while_there_is_a_next(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let (view, cx) = cx.add_window_view(|_, _| Open {
            page: 1,
            has_next: true,
        });
        cx.run_until_parked();
        assert!(cx.debug_bounds("pagination-count").is_some());
        let click = |cx: &mut gpui::VisualTestContext| {
            let bounds = cx.debug_bounds("pagination-next").expect("next rendered");
            cx.simulate_click(bounds.center(), Modifiers::default());
            cx.run_until_parked();
        };
        click(cx);
        click(cx);
        assert_eq!(view.read_with(cx, |view, _| view.page), 3);
        click(cx);
        assert_eq!(
            view.read_with(cx, |view, _| view.page),
            3,
            "no next page, Next does nothing"
        );
    }

    struct Pages {
        page: usize,
        changes: Rc<RefCell<Vec<usize>>>,
    }

    impl Render for Pages {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let changes = self.changes.clone();
            div().child(
                Pagination::new("pages")
                    .total_pages(10)
                    .page(self.page)
                    .on_change(cx.listener(move |this, page: &usize, _, cx| {
                        changes.borrow_mut().push(*page);
                        this.page = *page;
                        cx.notify();
                    })),
            )
        }
    }

    #[gpui::test]
    fn buttons_change_the_page(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let changes = Rc::new(RefCell::new(Vec::new()));
        let view_changes = changes.clone();
        let (view, cx) = cx.add_window_view(move |_, _| Pages {
            page: 1,
            changes: view_changes,
        });
        cx.run_until_parked();

        let click = |cx: &mut gpui::VisualTestContext, selector: &'static str| {
            let bounds = cx.debug_bounds(selector).expect("button rendered");
            cx.simulate_click(bounds.center(), Modifiers::default());
            cx.run_until_parked();
        };
        click(cx, "pagination-previous");
        click(cx, "pagination-page-1");
        click(cx, "pagination-next");
        click(cx, "pagination-page-10");
        click(cx, "pagination-next");
        click(cx, "pagination-page-8");
        click(cx, "pagination-previous");
        assert_eq!(*changes.borrow(), vec![2, 10, 8, 7]);
        assert_eq!(view.read_with(cx, |view, _| view.page), 7);
    }
}
