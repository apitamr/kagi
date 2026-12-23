//! Tabs: a controlled tab bar.

use std::{collections::BTreeSet, rc::Rc};

use gpui::{
    App, ElementId, FocusHandle, IntoElement, KeyBinding, SharedString, Window, actions, div,
    prelude::*, px,
};

use super::checkbox::ChangeHandler;
use crate::{
    styled::{DISABLED_OPACITY, FocusRingExt, Sizable},
    theme::{ActiveTheme, Radius, Size},
};

actions!(tabs, [NextTab, PrevTab, FirstTab, LastTab]);

const KEY_CONTEXT: &str = "Tabs";

pub(crate) fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("right", NextTab, Some(KEY_CONTEXT)),
        KeyBinding::new("left", PrevTab, Some(KEY_CONTEXT)),
        KeyBinding::new("home", FirstTab, Some(KEY_CONTEXT)),
        KeyBinding::new("end", LastTab, Some(KEY_CONTEXT)),
    ]);
}

/// Visual style of [`Tabs`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum TabsVariant {
    /// Segmented control on a muted track.
    #[default]
    Default,
    /// Underlined labels.
    Line,
}

/**
 * A controlled tab bar: the caller owns the selected index and renders the
 * panel for it. Arrow keys move between tabs, Home and End jump to the ends;
 * disabled tabs are skipped.
 *
 * ```ignore
 * Tabs::new("settings")
 *     .tabs(["Account", "Password"])
 *     .selected(self.tab)
 *     .on_change(cx.listener(|this, ix, _, cx| { this.tab = *ix; cx.notify(); }))
 * ```
 */
#[derive(IntoElement)]
pub struct Tabs {
    id: ElementId,
    labels: Vec<SharedString>,
    disabled: BTreeSet<usize>,
    selected: usize,
    variant: TabsVariant,
    size: Size,
    on_change: Option<ChangeHandler<usize>>,
}

impl Tabs {
    /// Creates an empty tab bar.
    #[must_use]
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            labels: Vec::new(),
            disabled: BTreeSet::new(),
            selected: 0,
            variant: TabsVariant::Default,
            size: Size::default(),
            on_change: None,
        }
    }

    /// Sets the tab labels.
    #[must_use]
    pub fn tabs<S: Into<SharedString>>(mut self, labels: impl IntoIterator<Item = S>) -> Self {
        self.labels = labels.into_iter().map(Into::into).collect();
        self
    }

    /// Disables the tabs at these indices.
    #[must_use]
    pub fn disabled_tabs(mut self, indices: impl IntoIterator<Item = usize>) -> Self {
        self.disabled = indices.into_iter().collect();
        self
    }

    /// Sets the selected index.
    #[must_use]
    pub fn selected(mut self, selected: usize) -> Self {
        self.selected = selected;
        self
    }

    /// Sets the visual variant.
    #[must_use]
    pub fn variant(mut self, variant: TabsVariant) -> Self {
        self.variant = variant;
        self
    }

    /// Called with the index of the tab the user picked.
    #[must_use]
    pub fn on_change(mut self, handler: impl Fn(&usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_change = Some(Rc::new(handler));
        self
    }
}

impl Sizable for Tabs {
    fn with_size(mut self, size: Size) -> Self {
        self.size = size;
        self
    }
}

impl RenderOnce for Tabs {
    #[allow(clippy::too_many_lines)] // Tabs, their styling and key handlers.
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = cx.theme().colors;
        let count = self.labels.len();
        let handles: Rc<Vec<FocusHandle>> = Rc::new(
            (0..count)
                .map(|ix| {
                    let id = ElementId::NamedChild(self.id.clone().into(), ix.to_string().into());
                    window
                        .use_keyed_state(id, cx, |_, cx| cx.focus_handle())
                        .read(cx)
                        .clone()
                })
                .collect(),
        );
        let size = self.size;
        let line = self.variant == TabsVariant::Line;
        let (tab_radius, list_radius) =
            (cx.theme().radius(Radius::Md), cx.theme().radius(Radius::Lg));

        // Moves selection *and* focus, so arrow keys behave like a radio group.
        let go_to = {
            let handles = handles.clone();
            let on_change = self.on_change.clone();
            move |ix: usize, window: &mut Window, cx: &mut App| {
                window.focus(&handles[ix], cx);
                if let Some(on_change) = &on_change {
                    on_change(&ix, window, cx);
                }
            }
        };
        let go_to = Rc::new(go_to);

        let enabled: Rc<Vec<usize>> = Rc::new(
            (0..count)
                .filter(|ix| !self.disabled.contains(ix))
                .collect(),
        );
        let step = {
            let (enabled, go_to) = (enabled.clone(), go_to.clone());
            move |from: usize, forward: bool, window: &mut Window, cx: &mut App| {
                let next = if forward {
                    enabled.iter().find(|&&ix| ix > from).or(enabled.first())
                } else {
                    enabled
                        .iter()
                        .rev()
                        .find(|&&ix| ix < from)
                        .or(enabled.last())
                };
                if let Some(&ix) = next {
                    go_to(ix, window, cx);
                }
            }
        };
        let step = Rc::new(step);

        let tabs = self.labels.into_iter().enumerate().map(|(ix, label)| {
            let active = ix == self.selected;
            let disabled = self.disabled.contains(&ix);
            let click = go_to.clone();
            let (next, prev) = (step.clone(), step.clone());
            let (first, last) = (enabled.clone(), enabled.clone());
            let (to_first, to_last) = (go_to.clone(), go_to.clone());
            div()
                .id(ix)
                .track_focus(&handles[ix].clone().tab_stop(active && !disabled))
                .flex()
                .items_center()
                .justify_center()
                .h(size.control_height() - px(if line { 0. } else { 6. }))
                .px(size.padding_x())
                .text_size(size.text_size())
                /*
                 * The border exists while inactive (transparent) so selection
                 * and the focus ring never shift layout.
                 */
                .map(|this| {
                    if line {
                        this.border_b_2()
                    } else {
                        this.border_1().rounded(tab_radius)
                    }
                })
                .border_color(gpui::transparent_black())
                .focus_ring(cx)
                .map(|this| match (line, active) {
                    (false, true) => this
                        .bg(c.background)
                        .text_color(c.foreground)
                        .border_color(c.border),
                    (true, true) => this.text_color(c.foreground).border_color(c.foreground),
                    (_, false) => this
                        .text_color(c.muted_foreground)
                        .when(!disabled, |this| this.hover(|s| s.text_color(c.foreground))),
                })
                .child(label)
                .when(disabled, |this| this.opacity(DISABLED_OPACITY))
                .when(!disabled, |this| {
                    this.cursor_pointer()
                        .on_click(move |_, window, cx| click(ix, window, cx))
                })
                .on_action(move |_: &NextTab, window, cx| next(ix, true, window, cx))
                .on_action(move |_: &PrevTab, window, cx| prev(ix, false, window, cx))
                .on_action(move |_: &FirstTab, window, cx| {
                    if let Some(&ix) = first.first() {
                        to_first(ix, window, cx);
                    }
                })
                .on_action(move |_: &LastTab, window, cx| {
                    if let Some(&ix) = last.last() {
                        to_last(ix, window, cx);
                    }
                })
        });

        /*
         * The bar's id scopes the per-tab `.id(ix)`s; without it two tab bars
         * in one parent would swallow each other's clicks.
         */
        div()
            .id(self.id)
            .key_context(KEY_CONTEXT)
            .flex()
            .items_center()
            .map(|this| {
                if line {
                    this.gap_1().border_b_1().border_color(c.border)
                } else {
                    // Hug the content instead of stretching in column layouts.
                    this.self_start()
                        .p(px(3.))
                        .gap_0p5()
                        .bg(c.muted)
                        .rounded(list_radius)
                }
            })
            .children(tabs)
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{Context, Modifiers, Render, TestAppContext, Window, div};

    use super::*;

    struct TwoTabBars {
        picks: Rc<RefCell<Vec<(&'static str, usize)>>>,
    }

    impl Render for TwoTabBars {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let bar = |name: &'static str, variant| {
                let picks = self.picks.clone();
                div().debug_selector(move || name.into()).child(
                    Tabs::new(name)
                        .variant(variant)
                        .tabs(["A", "B", "C"])
                        .on_change(move |ix, _, _| picks.borrow_mut().push((name, *ix))),
                )
            };
            div()
                .flex()
                .flex_col()
                .gap_4()
                .child(bar("first", TabsVariant::Default))
                .child(bar("second", TabsVariant::Line))
        }
    }

    #[gpui::test]
    fn sibling_tab_bars_are_independent(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let view_picks = picks.clone();
        let (_, cx) = cx.add_window_view(move |_, _| TwoTabBars { picks: view_picks });
        cx.run_until_parked();

        for name in ["second", "first"] {
            let bounds = cx.debug_bounds(name).expect("tab bar rendered");
            // Tabs hug the left edge; 16px in is inside tab "A".
            let target = gpui::point(bounds.left() + px(16.), bounds.center().y);
            cx.simulate_click(target, Modifiers::default());
        }
        assert_eq!(*picks.borrow(), vec![("second", 0), ("first", 0)]);
    }

    struct DisabledTabs {
        picks: Rc<RefCell<Vec<usize>>>,
    }

    impl Render for DisabledTabs {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let picks = self.picks.clone();
            div().debug_selector(|| "bar".into()).child(
                Tabs::new("bar")
                    .tabs(["A", "B", "C", "D"])
                    .disabled_tabs([1, 3])
                    .on_change(move |ix, _, _| picks.borrow_mut().push(*ix)),
            )
        }
    }

    #[gpui::test]
    fn keyboard_skips_disabled_tabs(cx: &mut TestAppContext) {
        cx.update(crate::init);
        let picks = Rc::new(RefCell::new(Vec::new()));
        let view_picks = picks.clone();
        let (_, cx) = cx.add_window_view(move |_, _| DisabledTabs { picks: view_picks });
        cx.run_until_parked();

        let bounds = cx.debug_bounds("bar").expect("tab bar rendered");
        cx.simulate_click(
            gpui::point(bounds.left() + px(16.), bounds.top() + px(12.)),
            Modifiers::default(),
        );
        cx.simulate_keystrokes("right right end home left");
        assert_eq!(*picks.borrow(), vec![0, 2, 0, 2, 0, 2]);
    }
}
