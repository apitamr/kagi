use std::{cell::RefCell, rc::Rc};

use gpui::{
    Context, IntoElement, Modifiers, Render, TestAppContext, VisualTestContext, Window, div, px,
};

use crate::prelude::*;

struct MenuView {
    picked: Rc<RefCell<Vec<&'static str>>>,
}

impl Render for MenuView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let pick = |label: &'static str, picked: &Rc<RefCell<Vec<&'static str>>>| {
            let picked = picked.clone();
            move |_: &mut Window, _: &mut gpui::App| picked.borrow_mut().push(label)
        };
        div().size_full().p(px(40.)).child(
            div().debug_selector(|| "trigger".into()).child(
                DropdownMenu::new("menu", Button::new("open").label("Open"))
                    .item(MenuItem::new("One").on_select(pick("one", &self.picked)))
                    .item(MenuItem::new("Disabled").disabled(true))
                    .separator()
                    .item(MenuItem::new("Two").on_select(pick("two", &self.picked))),
            ),
        )
    }
}

fn setup(cx: &mut TestAppContext) -> (Rc<RefCell<Vec<&'static str>>>, &mut VisualTestContext) {
    cx.update(crate::init);
    let picked = Rc::new(RefCell::new(Vec::new()));
    let view_picked = picked.clone();
    let (_, cx) = cx.add_window_view(move |_, _| MenuView {
        picked: view_picked,
    });
    cx.run_until_parked();
    (picked, cx)
}

fn click_trigger(cx: &mut VisualTestContext) {
    // The marker spans the row; the button hugs its left edge.
    let bounds = cx.debug_bounds("trigger").expect("trigger rendered");
    let on_button = gpui::point(bounds.left() + px(16.), bounds.center().y);
    cx.simulate_click(on_button, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn opens_below_trigger(cx: &mut TestAppContext) {
    let (_, cx) = setup(cx);
    assert!(cx.debug_bounds("ui-popup").is_none());
    click_trigger(cx);
    let trigger = cx.debug_bounds("trigger").unwrap();
    let popup = cx.debug_bounds("ui-popup").expect("popup open");
    assert_eq!(popup.left(), trigger.left());
    assert_eq!(popup.top(), trigger.bottom() + px(4.));
}

#[gpui::test]
fn keyboard_skips_disabled_and_selects(cx: &mut TestAppContext) {
    let (picked, cx) = setup(cx);
    click_trigger(cx);
    cx.simulate_keystrokes("down down enter");
    assert_eq!(*picked.borrow(), vec!["two"]);
    assert!(
        cx.debug_bounds("ui-popup").is_none(),
        "closes after selecting"
    );
}

#[gpui::test]
fn escape_and_trigger_toggle_close(cx: &mut TestAppContext) {
    let (picked, cx) = setup(cx);
    click_trigger(cx);
    cx.simulate_keystrokes("escape");
    assert!(cx.debug_bounds("ui-popup").is_none());

    click_trigger(cx);
    assert!(cx.debug_bounds("ui-popup").is_some());
    click_trigger(cx);
    assert!(
        cx.debug_bounds("ui-popup").is_none(),
        "trigger toggles closed"
    );
    assert!(picked.borrow().is_empty());
}

struct EndAlignedInColumn;

impl Render for EndAlignedInColumn {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        /*
         * A column stretches its children horizontally, the case that used to
         * make the recorded trigger bounds span the whole row.
         */
        div()
            .size_full()
            .flex()
            .flex_col()
            .pl(px(400.))
            .pt(px(40.))
            .child(
                DropdownMenu::new("more", Button::new("open").icon(IconName::Ellipsis))
                    .align(PopupAlign::End)
                    .item(MenuItem::new("One")),
            )
    }
}

#[gpui::test]
fn end_aligned_popup_hugs_trigger_in_column_layout(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let (_, cx) = cx.add_window_view(|_, _| EndAlignedInColumn);
    cx.run_until_parked();

    // The icon-only button is square: 32px at the default size.
    let trigger_right = px(400.) + Size::default().control_height();
    let trigger_center = gpui::point(px(416.), px(56.));
    cx.simulate_click(trigger_center, Modifiers::default());
    cx.run_until_parked();

    let popup = cx.debug_bounds("ui-popup").expect("popup open");
    assert_eq!(popup.right(), trigger_right);
}

#[test]
fn keyboard_navigation_wraps_and_skips() {
    use super::step;
    let selectable = [1, 2, 5];
    assert_eq!(step(None, &selectable, true), Some(1));
    assert_eq!(step(None, &selectable, false), Some(5));
    assert_eq!(step(Some(2), &selectable, true), Some(5));
    assert_eq!(step(Some(5), &selectable, true), Some(1));
    assert_eq!(step(Some(1), &selectable, false), Some(5));
    assert_eq!(step(None, &[], true), None);
}

struct LongMenu {
    picked: Rc<RefCell<Option<usize>>>,
}

impl Render for LongMenu {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut menu = DropdownMenu::new("menu", Button::new("open").label("Open"));
        for ix in 0..100 {
            let picked = self.picked.clone();
            let item = MenuItem::new(format!("Item {ix}"));
            menu = menu.item(item.on_select(move |_, _| *picked.borrow_mut() = Some(ix)));
        }
        div()
            .size_full()
            .child(div().debug_selector(|| "trigger".into()).child(menu))
    }
}

#[gpui::test]
fn a_menu_taller_than_the_window_scrolls_to_the_row_picked(cx: &mut TestAppContext) {
    cx.update(crate::init);
    let picked = Rc::new(RefCell::new(None));
    let view_picked = picked.clone();
    let (_, cx) = cx.add_window_view(move |_, _| LongMenu {
        picked: view_picked,
    });
    cx.run_until_parked();
    click_trigger(cx);
    let popup = cx.debug_bounds("ui-popup").expect("popup open");
    let window = cx.update(|window, _| window.viewport_size());
    assert!(popup.top() >= px(0.) && popup.bottom() <= window.height);

    // The last item, which the keyboard goes to, is now where the menu ends.
    cx.simulate_keystrokes("up");
    cx.run_until_parked();
    let at = gpui::point(popup.center().x, popup.bottom() - px(16.));
    cx.simulate_click(at, Modifiers::default());
    assert_eq!(*picked.borrow(), Some(99));
}
