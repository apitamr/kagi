use std::{cell::RefCell, rc::Rc};

use gpui::{
    Context, FocusHandle, IntoElement, Modifiers, MouseButton, Pixels, Point, Render,
    TestAppContext, VisualTestContext, Window, div, point, px,
};

use crate::prelude::*;

type Events = Rc<RefCell<Vec<TabBarEvent>>>;

struct TabsView {
    tabs: TabList,
    events: Events,
    content: FocusHandle,
    width: Pixels,
    offers_beside: bool,
}

impl Render for TabsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let bar = TabBar::new("bar")
            .list(&self.tabs)
            .on_event(cx.listener(|this, event: &TabBarEvent, _, cx| {
                this.events.borrow_mut().push(event.clone());
                this.tabs.apply(event);
                cx.notify();
            }))
            .content(
                div()
                    .track_focus(&self.content)
                    .debug_selector(|| "content".into())
                    .size_full(),
            );
        let bar = if self.offers_beside {
            bar.offers_beside()
        } else {
            bar
        };
        div().w(self.width).h(px(300.)).child(bar)
    }
}

fn setup(
    cx: &mut TestAppContext,
    tabs: TabList,
    width: f32,
) -> (Events, gpui::Entity<TabsView>, &mut VisualTestContext) {
    cx.update(crate::init);
    let events = Events::default();
    let view_events = events.clone();
    let (view, cx) = cx.add_window_view(move |_, cx| TabsView {
        tabs,
        events: view_events,
        content: cx.focus_handle(),
        width: px(width),
        offers_beside: false,
    });
    cx.run_until_parked();
    (events, view, cx)
}

fn four() -> TabList {
    let mut tabs = TabList::new();
    for name in ["a", "b", "c", "d"] {
        tabs.open(TabBarItem::new(name, format!("{name}.rs")));
    }
    tabs.activate("a");
    tabs
}

fn center(cx: &mut VisualTestContext, selector: &'static str) -> Point<Pixels> {
    cx.debug_bounds(selector)
        .unwrap_or_else(|| panic!("{selector} rendered"))
        .center()
}

fn ids(view: &gpui::Entity<TabsView>, cx: &mut VisualTestContext) -> Vec<String> {
    view.read_with(cx, |v, _| {
        v.tabs.items().iter().map(|t| t.id().to_string()).collect()
    })
}

fn active(view: &gpui::Entity<TabsView>, cx: &mut VisualTestContext) -> Option<String> {
    view.read_with(cx, |v, _| v.tabs.active().map(ToString::to_string))
}

#[gpui::test]
fn click_activates_and_close_button_closes(cx: &mut TestAppContext) {
    let (events, view, cx) = setup(cx, four(), 800.);

    let c = center(cx, "tab-c");
    cx.simulate_click(c, Modifiers::default());
    assert_eq!(active(&view, cx).as_deref(), Some("c"));

    let close = center(cx, "close-c");
    cx.simulate_mouse_move(close, None, Modifiers::default());
    cx.simulate_click(close, Modifiers::default());
    assert_eq!(ids(&view, cx), ["a", "b", "d"]);
    assert_eq!(active(&view, cx).as_deref(), Some("d"));
    assert_eq!(
        *events.borrow(),
        [
            TabBarEvent::Activate("c".into()),
            TabBarEvent::Close(vec!["c".into()]),
        ]
    );

    let b = center(cx, "tab-b");
    cx.simulate_mouse_down(b, MouseButton::Middle, Modifiers::default());
    cx.simulate_mouse_up(b, MouseButton::Middle, Modifiers::default());
    assert_eq!(ids(&view, cx), ["a", "d"]);
}

#[gpui::test]
fn clicking_a_tab_leaves_focus_in_the_content(cx: &mut TestAppContext) {
    let (_, view, cx) = setup(cx, four(), 800.);
    let content = view.read_with(cx, |v, _| v.content.clone());
    cx.update(|window, cx| window.focus(&content, cx));

    let b = center(cx, "tab-b");
    cx.simulate_click(b, Modifiers::default());
    assert_eq!(active(&view, cx).as_deref(), Some("b"));
    cx.update(|window, _| assert!(content.is_focused(window)));
}

#[gpui::test]
fn shortcuts_work_from_the_content(cx: &mut TestAppContext) {
    let (_, view, cx) = setup(cx, four(), 800.);
    let content = view.read_with(cx, |v, _| v.content.clone());
    cx.update(|window, cx| window.focus(&content, cx));

    cx.simulate_keystrokes("ctrl-tab ctrl-tab");
    assert_eq!(active(&view, cx).as_deref(), Some("c"));
    cx.simulate_keystrokes("ctrl-shift-tab ctrl-shift-tab ctrl-shift-tab");
    assert_eq!(active(&view, cx).as_deref(), Some("d"));

    let (second, last) = if cfg!(target_os = "macos") {
        ("cmd-2", "cmd-9")
    } else {
        ("alt-2", "alt-9")
    };
    cx.simulate_keystrokes(second);
    assert_eq!(active(&view, cx).as_deref(), Some("b"));
    cx.simulate_keystrokes(last);
    assert_eq!(active(&view, cx).as_deref(), Some("d"));

    cx.simulate_keystrokes("secondary-w");
    assert_eq!(ids(&view, cx), ["a", "b", "c"]);
    assert_eq!(active(&view, cx).as_deref(), Some("c"));
    cx.update(|window, _| assert!(content.is_focused(window)));
}

#[gpui::test]
fn the_strip_is_one_tab_stop_with_arrow_keys(cx: &mut TestAppContext) {
    let (_, view, cx) = setup(cx, four(), 800.);
    cx.update(Window::focus_next);

    cx.simulate_keystrokes("right right");
    assert_eq!(active(&view, cx).as_deref(), Some("c"));
    cx.simulate_keystrokes("end");
    assert_eq!(active(&view, cx).as_deref(), Some("d"));
    cx.simulate_keystrokes("right");
    assert_eq!(active(&view, cx).as_deref(), Some("a"));

    cx.simulate_keystrokes("delete");
    assert_eq!(ids(&view, cx), ["b", "c", "d"]);
    assert_eq!(active(&view, cx).as_deref(), Some("b"));
    cx.simulate_keystrokes("right");
    assert_eq!(active(&view, cx).as_deref(), Some("c"));
}

#[gpui::test]
fn dragging_a_tab_reorders(cx: &mut TestAppContext) {
    let (events, view, cx) = setup(cx, four(), 800.);
    let (a, c) = (center(cx, "tab-a"), center(cx, "tab-c"));
    let none = Modifiers::default();
    let button = Some(MouseButton::Left);

    cx.simulate_mouse_down(a, MouseButton::Left, none);
    cx.simulate_mouse_move(a + point(px(10.), px(0.)), button, none);
    cx.simulate_mouse_move(c, button, none);
    cx.simulate_mouse_up(c, MouseButton::Left, none);
    assert_eq!(ids(&view, cx), ["b", "c", "a", "d"]);
    assert!(events.borrow().contains(&TabBarEvent::Move {
        id: "a".into(),
        to: 2
    }));
}

#[gpui::test]
fn menu_closes_others_but_keeps_pinned_tabs(cx: &mut TestAppContext) {
    let mut tabs = four();
    tabs.set_pinned("d", true);
    let (_, view, cx) = setup(cx, tabs, 800.);
    assert_eq!(ids(&view, cx), ["d", "a", "b", "c"]);

    let b = center(cx, "tab-b");
    cx.simulate_mouse_move(b, None, Modifiers::default());
    cx.simulate_mouse_down(b, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(b, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_keystrokes("down down enter");
    assert_eq!(ids(&view, cx), ["d", "b"]);
}

#[gpui::test]
fn show_beside_is_reported_and_leaves_the_tabs_alone(cx: &mut TestAppContext) {
    let (events, view, cx) = setup(cx, four(), 800.);
    view.update(cx, |view, cx| {
        view.offers_beside = true;
        cx.notify();
    });
    cx.run_until_parked();
    let active_before = active(&view, cx);

    let b = center(cx, "tab-b");
    cx.simulate_mouse_move(b, None, Modifiers::default());
    cx.simulate_mouse_down(b, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(b, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_keystrokes("up enter");

    assert_eq!(
        events.borrow().last(),
        Some(&TabBarEvent::Beside("b".into()))
    );
    assert_eq!(active(&view, cx), active_before);
    assert_eq!(ids(&view, cx), ["a", "b", "c", "d"]);
}

#[gpui::test]
fn a_tab_dragged_onto_the_content_lands_on_the_side_under_it(cx: &mut TestAppContext) {
    let (events, view, cx) = setup(cx, four(), 800.);
    view.update(cx, |view, cx| {
        view.offers_beside = true;
        cx.notify();
    });
    cx.run_until_parked();
    let none = Modifiers::default();
    let button = Some(MouseButton::Left);

    let content = cx.debug_bounds("content").expect("the content");
    let right = point(content.right() - px(20.), content.center().y);
    let a = center(cx, "tab-a");
    cx.simulate_mouse_down(a, MouseButton::Left, none);
    cx.simulate_mouse_move(a + point(px(10.), px(0.)), button, none);
    cx.simulate_mouse_move(right, button, none);
    cx.simulate_mouse_up(right, MouseButton::Left, none);
    cx.run_until_parked();

    assert_eq!(
        events.borrow().last(),
        Some(&TabBarEvent::DropBeside {
            id: "a".into(),
            side: TabSide::Right,
        })
    );
}

#[gpui::test]
fn preview_tabs_are_kept_by_double_click(cx: &mut TestAppContext) {
    let mut tabs = four();
    tabs.open(TabBarItem::new("p", "p.rs").preview(true));
    let (events, view, cx) = setup(cx, tabs, 800.);

    let p = center(cx, "tab-p");
    cx.simulate_event(gpui::MouseDownEvent {
        position: p,
        button: MouseButton::Left,
        modifiers: Modifiers::default(),
        click_count: 2,
        first_mouse: false,
    });
    cx.simulate_event(gpui::MouseUpEvent {
        position: p,
        button: MouseButton::Left,
        modifiers: Modifiers::default(),
        click_count: 2,
    });
    assert!(events.borrow().contains(&TabBarEvent::KeepOpen("p".into())));
    view.read_with(cx, |v, _| assert!(!v.tabs.get("p").unwrap().is_preview()));
}

#[gpui::test]
fn the_active_tab_scrolls_into_view(cx: &mut TestAppContext) {
    let mut tabs = TabList::new();
    for ix in 0..20 {
        tabs.open(TabBarItem::new(format!("t{ix}"), format!("file-{ix}.rs")));
    }
    tabs.activate("t0");
    let (_, view, cx) = setup(cx, tabs, 300.);
    let bar = cx.debug_bounds("content").expect("content rendered");

    view.update(cx, |v, cx| {
        v.tabs.activate("t19");
        cx.notify();
    });
    cx.run_until_parked();
    // Scrolling applies during layout; one more frame shows it.
    view.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    let last = cx.debug_bounds("tab-t19").expect("last tab rendered");
    assert!(
        last.right() <= bar.right() + px(1.),
        "{last:?} should be within {bar:?}"
    );
}

struct PlainView {
    tabs: TabList,
}

impl Render for PlainView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().w(px(800.)).h(px(300.)).child(
            TabBar::new("bar")
                .list(&self.tabs)
                .on_event(cx.listener(|this, event: &TabBarEvent, _, cx| {
                    this.tabs.apply(event);
                    cx.notify();
                }))
                .content(div().debug_selector(|| "content".into()).size_full()),
        )
    }
}

#[gpui::test]
fn shortcuts_work_after_clicking_a_tab_or_plain_content(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (view, cx) = cx.add_window_view(|_, _| PlainView { tabs: four() });
    cx.run_until_parked();
    let active = |cx: &mut VisualTestContext| {
        view.read_with(cx, |v, _| v.tabs.active().map(ToString::to_string))
    };

    let b = center(cx, "tab-b");
    cx.simulate_click(b, Modifiers::default());
    cx.simulate_keystrokes("ctrl-tab");
    assert_eq!(active(cx).as_deref(), Some("c"));

    cx.update(Window::blur);
    let content = center(cx, "content");
    cx.simulate_click(content, Modifiers::default());
    let first = if cfg!(target_os = "macos") {
        "cmd-1"
    } else {
        "alt-1"
    };
    cx.simulate_keystrokes(first);
    assert_eq!(active(cx).as_deref(), Some("a"));
    cx.simulate_keystrokes("secondary-w");
    assert_eq!(active(cx).as_deref(), Some("b"));
}

#[test]
fn set_label_renames_only_that_tab() {
    let mut list = TabList::new();
    list.open(TabBarItem::new("a", "Query 1"));
    list.open(TabBarItem::new("b", "Query 2"));
    list.set_label("a", "report.sql");
    list.set_label("missing", "x");
    let labels: Vec<_> = list.items().iter().map(|i| i.label().to_string()).collect();
    assert_eq!(labels, ["report.sql", "Query 2"]);
}
