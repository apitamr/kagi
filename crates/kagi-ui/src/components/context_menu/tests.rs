use std::{cell::RefCell, rc::Rc};

use gpui::{
    Context, IntoElement, Modifiers, MouseButton, Point, Render, TestAppContext, VisualTestContext,
    Window, div, point, px,
};

use crate::prelude::*;

struct MenuView {
    picked: Rc<RefCell<Vec<&'static str>>>,
    opened: Rc<RefCell<Vec<Point<gpui::Pixels>>>>,
}

impl Render for MenuView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pick = |label: &'static str, picked: &Rc<RefCell<Vec<&'static str>>>| {
            let picked = picked.clone();
            move |_: &mut Window, _: &mut gpui::App| picked.borrow_mut().push(label)
        };
        let opened = self.opened.clone();
        div().size_full().p(px(40.)).child(
            ContextMenu::new("menu")
                .item(MenuItem::new("One").on_select(pick("one", &self.picked)))
                .item(MenuItem::new("Disabled").disabled(true))
                .separator()
                .item(MenuItem::new("Two").on_select(pick("two", &self.picked)))
                .on_open(move |position, _, _| opened.borrow_mut().push(*position))
                .child(
                    div()
                        .debug_selector(|| "target".into())
                        .size(px(200.))
                        .child("Right-click me"),
                ),
        )
    }
}

type Picked = Rc<RefCell<Vec<&'static str>>>;
type Opened = Rc<RefCell<Vec<Point<gpui::Pixels>>>>;

fn setup(cx: &mut TestAppContext) -> (Picked, Opened, &mut VisualTestContext) {
    cx.update(crate::init);
    let picked = Rc::new(RefCell::new(Vec::new()));
    let opened = Rc::new(RefCell::new(Vec::new()));
    let (view_picked, view_opened) = (picked.clone(), opened.clone());
    let (_, cx) = cx.add_window_view(move |_, _| MenuView {
        picked: view_picked,
        opened: view_opened,
    });
    cx.run_until_parked();
    (picked, opened, cx)
}

/**
 * Right-clicks at `position`. The move first, because an open popup reads
 * the window's mouse position to decide whether a click fell outside it.
 */
fn right_click(cx: &mut VisualTestContext, position: Point<gpui::Pixels>) {
    cx.simulate_mouse_move(position, None, Modifiers::default());
    cx.simulate_mouse_down(position, MouseButton::Right, Modifiers::default());
    cx.simulate_mouse_up(position, MouseButton::Right, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn opens_at_the_cursor(cx: &mut TestAppContext) {
    let (_, opened, cx) = setup(cx);
    assert!(cx.debug_bounds("ui-popup").is_none());

    let target = cx.debug_bounds("target").expect("target rendered");
    let cursor = target.center();
    right_click(cx, cursor);

    let popup = cx.debug_bounds("ui-popup").expect("popup open");
    assert_eq!(popup.left(), cursor.x);
    assert_eq!(popup.top(), cursor.y + px(4.));
    assert_eq!(*opened.borrow(), vec![cursor], "on_open gets the cursor");
}

#[gpui::test]
fn left_click_does_not_open_it(cx: &mut TestAppContext) {
    let (_, opened, cx) = setup(cx);
    let target = cx.debug_bounds("target").unwrap();
    cx.simulate_click(target.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(cx.debug_bounds("ui-popup").is_none());
    assert!(opened.borrow().is_empty());
}

#[gpui::test]
fn keyboard_skips_disabled_and_selects(cx: &mut TestAppContext) {
    let (picked, _, cx) = setup(cx);
    let target = cx.debug_bounds("target").unwrap();
    right_click(cx, target.center());

    cx.simulate_keystrokes("down down enter");
    assert_eq!(*picked.borrow(), vec!["two"]);
    assert!(
        cx.debug_bounds("ui-popup").is_none(),
        "closes after selecting"
    );
}

#[gpui::test]
fn escape_closes_it(cx: &mut TestAppContext) {
    let (_, _, cx) = setup(cx);
    let target = cx.debug_bounds("target").unwrap();
    right_click(cx, target.center());
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("ui-popup").is_none());
}

#[gpui::test]
fn right_clicking_elsewhere_moves_it(cx: &mut TestAppContext) {
    let (_, opened, cx) = setup(cx);
    let target = cx.debug_bounds("target").unwrap();
    let first = target.origin + point(px(10.), px(10.));
    right_click(cx, first);
    assert_eq!(cx.debug_bounds("ui-popup").unwrap().left(), first.x);

    /*
     * Well below the first menu: a right-click *inside* an open menu is
     * ignored, so this has to land on the target but outside the popup.
     */
    let second = target.origin + point(px(60.), px(190.));
    right_click(cx, second);
    let popup = cx.debug_bounds("ui-popup").expect("still open");
    assert_eq!(popup.left(), second.x, "reopened at the new cursor");
    assert_eq!(popup.top(), second.y + px(4.));
    assert_eq!(opened.borrow().len(), 2);
}

struct SizedMenuView;

impl Render for SizedMenuView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size(px(300.)).flex().flex_col().child(
            ContextMenu::new("sized")
                .item(MenuItem::new("One"))
                .flex_1()
                .size_full()
                .child(div().debug_selector(|| "filler".into()).size_full()),
        )
    }
}

#[gpui::test]
fn style_sizes_the_menu_and_its_content(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, _| SizedMenuView);
    cx.run_until_parked();
    let filler = cx.debug_bounds("filler").expect("filler is rendered");
    assert_eq!(filler.size, gpui::size(px(300.), px(300.)));
}
